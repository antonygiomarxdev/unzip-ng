//! Reading the ZIP container itself.
//!
//! This module walks the structure of an archive and keeps every field exactly
//! as it appears in the file: the end of central directory record, the central
//! directory, the local file headers and the extra fields. Nothing here decodes
//! a name, inflates data or trusts a declared length; a malformed archive ends
//! in an error or a warning, never in a panic.

pub mod central;
pub mod eocd;
pub mod extra;
pub mod local;

use std::fmt;
use std::io::{Read, Seek, SeekFrom};

use central::CentralEntry;

/// What can go wrong while reading the container.
#[derive(Debug)]
pub enum ArchiveError {
    /// The underlying reader failed.
    Io(std::io::Error),
    /// No end of central directory record was found: this is not a zip.
    NotZip,
    /// The archive ends in the middle of `what`.
    Truncated { what: &'static str },
    /// `expected` is not the signature at `offset`.
    BadSignature { offset: u64, expected: u32 },
    /// The archive is a zip, but its structure does not add up.
    Invalid { what: &'static str },
}

impl fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ArchiveError::Io(err) => write!(f, "i/o error: {err}"),
            ArchiveError::NotZip => write!(f, "no end of central directory record"),
            ArchiveError::Truncated { what } => write!(f, "archive ends inside {what}"),
            ArchiveError::BadSignature { offset, expected } => {
                write!(f, "expected signature {expected:#010x} at offset {offset}")
            }
            ArchiveError::Invalid { what } => write!(f, "invalid zip: {what}"),
        }
    }
}

impl std::error::Error for ArchiveError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ArchiveError::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<std::io::Error> for ArchiveError {
    fn from(err: std::io::Error) -> ArchiveError {
        ArchiveError::Io(err)
    }
}

/// Something the archive does that a strict reader should say out loud but
/// never refuse: Info-ZIP prints these and carries on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Warning {
    /// The central directory does not start where the same archive would put
    /// it: bytes were prepended to the file (positive) or are missing
    /// (negative). An SFX stub or a concatenated file causes this.
    ExtraBytes { bytes: i64 },
    /// An extra field declares more bytes than are left, at this offset
    /// inside the extra area of entry `entry`.
    MalformedExtra {
        entry: usize,
        offset_in_extra: usize,
    },
    /// Entry `entry` has a 0xFFFFFFFF/0xFFFF field but no usable 0x0001 extra
    /// field, so the 32-bit value is what we have.
    MissingZip64Extra { entry: usize },
    /// The end record declares a different number of central entries than the
    /// central directory holds.
    EntryCountMismatch { declared: u64, found: u64 },
}

/// The central directory of an archive, in archive order.
///
/// A `Vec` on purpose: a zip may hold the same name twice and Info-ZIP keeps
/// both, so there is no map here.
#[derive(Debug, Clone)]
pub struct Directory {
    pub entries: Vec<CentralEntry>,
    /// The archive comment from the end record.
    pub comment: Vec<u8>,
    /// The disk this archive starts on, as declared.
    pub disk_number: u32,
    /// Where the central directory starts, as declared by the end record.
    /// Compare with [`Directory::prefix_bytes`]: the bytes on disk are at
    /// `cd_offset + prefix_bytes`.
    pub cd_offset: u64,
    /// How many bytes of central directory the end record declares.
    pub cd_size: u64,
    /// How many entries the end record declares.
    pub entry_count_declared: u64,
    /// How far the central directory really sits from where it says it is:
    /// the number of bytes in front of the archive, negative when the archive
    /// claims more bytes than it holds.
    pub prefix_bytes: i64,
    pub warnings: Vec<Warning>,
}

/// Read the whole central directory.
///
/// The directory is located by its size rather than by its declared offset, so
/// a prepended SFX stub or a concatenated file still yields every entry; the
/// difference is reported as [`Warning::ExtraBytes`].
pub fn read_directory<R: Read + Seek>(r: &mut R) -> Result<Directory, ArchiveError> {
    let eocd = eocd::find_eocd(r)?;

    let mut entry_count = u64::from(eocd.entries_total);
    let mut cd_size = u64::from(eocd.cd_size);
    let mut cd_offset = u64::from(eocd.cd_offset);
    let mut disk_number = u32::from(eocd.disk_number);
    let mut cd_end = eocd.offset;

    let zip64_asked = eocd.disk_number == u16::MAX
        || eocd.cd_disk == u16::MAX
        || eocd.entries_this_disk == u16::MAX
        || eocd.entries_total == u16::MAX
        || eocd.cd_size == u32::MAX
        || eocd.cd_offset == u32::MAX;
    if zip64_asked && let Some(zip64) = eocd::read_zip64(r, eocd.offset)? {
        entry_count = zip64.entries_total;
        cd_size = zip64.cd_size;
        cd_offset = zip64.cd_offset;
        disk_number = zip64.disk_number;
        cd_end = zip64.offset;
    }

    if cd_size > cd_end {
        return Err(ArchiveError::Invalid {
            what: "central directory larger than the bytes before the end record",
        });
    }
    // The central directory ends where the end record starts, so its own size
    // says where it really starts, whatever offset the record declares.
    let cd_start = cd_end - cd_size;
    let prefix_bytes = to_i64(cd_start).saturating_sub(to_i64(cd_offset));

    let mut warnings = Vec::new();
    if prefix_bytes != 0 {
        warnings.push(Warning::ExtraBytes {
            bytes: prefix_bytes,
        });
    }

    // Cap the reservation by what the file can hold: a declared count is not
    // a budget.
    let file_len = r.seek(SeekFrom::End(0))?;
    let capacity = usize::try_from(entry_count.min(file_len / 46)).unwrap_or(0);
    let mut entries = Vec::with_capacity(capacity);
    r.seek(SeekFrom::Start(cd_start))?;

    let mut found = 0u64;
    while found < entry_count {
        let header_offset = r.stream_position()?;
        match read_fixed::<4, R>(r, "central directory header signature") {
            Ok(signature) if u32::from_le_bytes(signature) == central::CENTRAL_SIG => {}
            Ok(_) if found == 0 => {
                return Err(ArchiveError::BadSignature {
                    offset: header_offset,
                    expected: central::CENTRAL_SIG,
                });
            }
            Ok(_) => {
                warnings.push(Warning::EntryCountMismatch {
                    declared: entry_count,
                    found,
                });
                break;
            }
            Err(err) if found == 0 => return Err(err),
            Err(_) => {
                warnings.push(Warning::EntryCountMismatch {
                    declared: entry_count,
                    found,
                });
                break;
            }
        }
        r.seek(SeekFrom::Start(header_offset))?;
        let index = usize::try_from(found).unwrap_or(usize::MAX);
        let entry = central::read_central_entry(r, index, header_offset, &mut warnings)?;
        entries.push(entry);
        found += 1;
    }

    Ok(Directory {
        entries,
        comment: eocd.comment,
        disk_number,
        cd_offset,
        cd_size,
        entry_count_declared: entry_count,
        prefix_bytes,
        warnings,
    })
}

/// A little-endian `u16` at `offset`, or `None` when the slice is too short.
pub(crate) fn u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
    let bytes = bytes.get(offset..offset.checked_add(2)?)?;
    <[u8; 2]>::try_from(bytes).ok().map(u16::from_le_bytes)
}

/// A little-endian `u32` at `offset`, or `None` when the slice is too short.
pub(crate) fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    let bytes = bytes.get(offset..offset.checked_add(4)?)?;
    <[u8; 4]>::try_from(bytes).ok().map(u32::from_le_bytes)
}

/// A little-endian `u64` at `offset`, or `None` when the slice is too short.
pub(crate) fn u64_at(bytes: &[u8], offset: usize) -> Option<u64> {
    let bytes = bytes.get(offset..offset.checked_add(8)?)?;
    <[u8; 8]>::try_from(bytes).ok().map(u64::from_le_bytes)
}

/// A little-endian `i32` at `offset`, or `None` when the slice is too short.
pub(crate) fn i32_at(bytes: &[u8], offset: usize) -> Option<i32> {
    u32_at(bytes, offset).map(|value| value as i32)
}

/// Read exactly `N` bytes, or say which structure was cut short.
pub(crate) fn read_fixed<const N: usize, R: Read>(
    reader: &mut R,
    what: &'static str,
) -> Result<[u8; N], ArchiveError> {
    let mut buffer = [0u8; N];
    reader
        .read_exact(&mut buffer)
        .map_err(|err| io_error(err, what))?;
    Ok(buffer)
}

/// Read `len` bytes, growing the buffer only as bytes actually arrive.
///
/// A declared length is never trusted for an allocation: a file that claims
/// more than it holds yields [`ArchiveError::Truncated`].
pub(crate) fn read_vec<R: Read>(
    reader: &mut R,
    len: usize,
    what: &'static str,
) -> Result<Vec<u8>, ArchiveError> {
    let mut buffer = Vec::new();
    let mut limited = reader.take(len as u64);
    let taken = limited
        .read_to_end(&mut buffer)
        .map_err(|err| io_error(err, what))?;
    if taken < len {
        return Err(ArchiveError::Truncated { what });
    }
    Ok(buffer)
}

/// Map a read error: hitting the end of the file is a truncated structure.
pub(crate) fn io_error(err: std::io::Error, what: &'static str) -> ArchiveError {
    if err.kind() == std::io::ErrorKind::UnexpectedEof {
        ArchiveError::Truncated { what }
    } else {
        ArchiveError::Io(err)
    }
}

/// Narrow a `u64` to `i64`, saturating instead of wrapping.
pub(crate) fn to_i64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/");

    /// Every fixture and the names `unzip -Z1` prints for it.
    const ALL: &[(&str, &[&str])] = &[
        ("basic.zip", &["a.txt", "b.txt", "sub/", "sub/c.txt"]),
        ("comment.zip", &["a.txt"]),
        ("corrupt.zip", &["a.txt", "b.txt", "sub/", "sub/c.txt"]),
        ("empty-dir.zip", &["empty/", "keep.txt"]),
        ("exec.zip", &["run.sh"]),
        (
            "nested.zip",
            &[
                "l1/",
                "l1/top.txt",
                "l1/l2/",
                "l1/l2/l3/",
                "l1/l2/l3/deep.txt",
            ],
        ),
        ("with-symlink.zip", &["target.txt", "link.txt"]),
    ];

    fn fixture(name: &str) -> Vec<u8> {
        let path = format!("{FIXTURES}{name}");
        std::fs::read(&path).unwrap_or_else(|err| panic!("cannot read {path}: {err}"))
    }

    fn directory(bytes: &[u8]) -> Result<Directory, ArchiveError> {
        read_directory(&mut Cursor::new(bytes))
    }

    fn dir(bytes: &[u8]) -> Directory {
        directory(bytes).unwrap_or_else(|err| panic!("read_directory: {err}"))
    }

    fn names(archive: &Directory) -> Vec<String> {
        archive
            .entries
            .iter()
            .map(|entry| String::from_utf8_lossy(&entry.name).into_owned())
            .collect()
    }

    /// The real file position of an entry's local header: the raw value moved
    /// by the bytes in front of the archive.
    fn local_offset(archive: &Directory, entry: &CentralEntry) -> u64 {
        let offset = i128::from(entry.local_header_offset) + i128::from(archive.prefix_bytes);
        assert!(offset >= 0, "local header offset went negative");
        u64::try_from(offset).expect("offset fits")
    }

    #[test]
    fn fixture_entries_match_unzip() {
        for (name, expected) in ALL {
            let bytes = fixture(name);
            let archive = dir(&bytes);
            assert_eq!(names(&archive), *expected, "{name}");
            assert_eq!(
                archive.entry_count_declared,
                expected.len() as u64,
                "{name}"
            );
            assert_eq!(archive.prefix_bytes, 0, "{name}");
            assert!(
                archive.warnings.is_empty(),
                "{name}: {:?}",
                archive.warnings
            );
        }
    }

    #[test]
    fn comment_is_kept() {
        let archive = dir(&fixture("comment.zip"));
        assert_eq!(archive.comment.as_slice(), b"fixture comment");
        assert_eq!(names(&archive), &["a.txt"]);
    }

    #[test]
    fn not_a_zip_is_an_error() {
        let bytes = fixture("not-a-zip.zip");
        assert!(matches!(directory(&bytes), Err(ArchiveError::NotZip)));
    }

    #[test]
    fn unix_attributes_are_kept_raw() {
        let archive = dir(&fixture("with-symlink.zip"));
        let attrs: Vec<u32> = archive
            .entries
            .iter()
            .map(|entry| entry.external_attrs)
            .collect();
        assert_eq!(attrs, vec![0x81A4_0000, 0xA1FF_0000]);
    }

    #[test]
    fn local_headers_match_central_names() {
        for (name, _) in ALL {
            let bytes = fixture(name);
            let archive = dir(&bytes);
            for entry in &archive.entries {
                let offset = local_offset(&archive, entry);
                let local = local::read_local_header(&mut Cursor::new(&bytes), offset)
                    .unwrap_or_else(|err| panic!("{name}: local header at {offset}: {err}"));
                assert_eq!(local.name, entry.name, "{name}");
                assert_eq!(local.header_offset, offset, "{name}");
                assert!(local.data_start <= bytes.len() as u64, "{name}");
            }
        }
    }

    /// Build a stored-only archive by hand, so a test can write what no zip
    /// tool writes for us, such as the same name twice.
    fn build_stored(entries: &[(&str, &[u8])]) -> Vec<u8> {
        build_stored_with(entries, &[])
    }

    /// The same, with `central_extra` appended to every central header's extra
    /// area. A local header keeps an empty extra field.
    fn build_stored_with(entries: &[(&str, &[u8])], central_extra: &[u8]) -> Vec<u8> {
        let mut out: Vec<u8> = Vec::new();
        let mut offsets: Vec<u32> = Vec::new();
        for (name, data) in entries {
            offsets.push(u32::try_from(out.len()).expect("offset fits"));
            let size = u32::try_from(data.len()).expect("size fits");
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&10u16.to_le_bytes()); // version needed
            out.extend_from_slice(&0u16.to_le_bytes()); // flags
            out.extend_from_slice(&0u16.to_le_bytes()); // method: stored
            out.extend_from_slice(&0u16.to_le_bytes()); // time
            out.extend_from_slice(&0x21u16.to_le_bytes()); // date: 1980-01-01
            out.extend_from_slice(&0u32.to_le_bytes()); // crc32, unused here
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&u16::try_from(name.len()).expect("name fits").to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // extra length
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);
        }
        let cd_start = u32::try_from(out.len()).expect("offset fits");
        for (index, (name, data)) in entries.iter().enumerate() {
            let size = u32::try_from(data.len()).expect("size fits");
            out.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            out.extend_from_slice(&0x031Eu16.to_le_bytes()); // version made by: unix
            out.extend_from_slice(&10u16.to_le_bytes()); // version needed
            out.extend_from_slice(&0u16.to_le_bytes()); // flags
            out.extend_from_slice(&0u16.to_le_bytes()); // method: stored
            out.extend_from_slice(&0u16.to_le_bytes()); // time
            out.extend_from_slice(&0x21u16.to_le_bytes()); // date
            out.extend_from_slice(&0u32.to_le_bytes()); // crc32
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&u16::try_from(name.len()).expect("name fits").to_le_bytes());
            out.extend_from_slice(
                &u16::try_from(central_extra.len())
                    .expect("extra fits")
                    .to_le_bytes(),
            );
            out.extend_from_slice(&0u16.to_le_bytes()); // comment length
            out.extend_from_slice(&0u16.to_le_bytes()); // disk start
            out.extend_from_slice(&0u16.to_le_bytes()); // internal attributes
            out.extend_from_slice(&0x81A4_0000u32.to_le_bytes()); // external attributes
            out.extend_from_slice(&offsets[index].to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(central_extra);
        }
        let cd_size = u32::try_from(out.len()).expect("offset fits") - cd_start;
        let count = u16::try_from(entries.len()).expect("count fits");
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // this disk
        out.extend_from_slice(&0u16.to_le_bytes()); // disk with the directory
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_start.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // comment length
        out
    }

    #[test]
    fn duplicate_names_are_both_kept() {
        let bytes = build_stored(&[("dup.txt", b"one"), ("dup.txt", b"two")]);
        let archive = dir(&bytes);
        assert_eq!(archive.entries.len(), 2);
        assert_eq!(names(&archive), &["dup.txt", "dup.txt"]);
        assert_ne!(
            archive.entries.first().map(|entry| entry.header_offset),
            archive.entries.last().map(|entry| entry.header_offset)
        );
        assert_eq!(archive.entry_count_declared, 2);
    }

    #[test]
    fn a_broken_first_entry_is_an_error() {
        let mut bytes = build_stored(&[("a.txt", b"alpha\n")]);
        let cd = bytes
            .windows(4)
            .position(|window| window == 0x0201_4b50u32.to_le_bytes())
            .expect("central header");
        bytes
            .get_mut(cd..cd + 4)
            .expect("signature")
            .copy_from_slice(&0u32.to_le_bytes());
        assert!(matches!(
            directory(&bytes),
            Err(ArchiveError::BadSignature { .. })
        ));
    }

    #[test]
    fn a_wrong_entry_count_is_a_warning() {
        let mut bytes = build_stored(&[("a.txt", b"alpha\n")]);
        let record = bytes.len() - 22;
        // Both counts in the end record claim three entries; the directory
        // holds one and is followed by the end record.
        bytes
            .get_mut(record + 8..record + 12)
            .expect("counts")
            .copy_from_slice(&[3, 0, 3, 0]);

        let archive = dir(&bytes);
        assert_eq!(archive.entries.len(), 1);
        assert_eq!(archive.entry_count_declared, 3);
        assert!(
            archive.warnings.contains(&Warning::EntryCountMismatch {
                declared: 3,
                found: 1
            }),
            "{:?}",
            archive.warnings
        );
    }

    #[test]
    fn prefix_bytes_are_reported() {
        let mut bytes = vec![0u8; 100];
        bytes.extend_from_slice(&fixture("basic.zip"));
        let archive = dir(&bytes);
        assert_eq!(archive.prefix_bytes, 100);
        assert_eq!(archive.entries.len(), 4);
        assert_eq!(names(&archive), &["a.txt", "b.txt", "sub/", "sub/c.txt"]);
        assert!(
            archive
                .warnings
                .contains(&Warning::ExtraBytes { bytes: 100 })
        );

        let entry = archive.entries.first().expect("one entry");
        let offset = local_offset(&archive, entry);
        assert_eq!(offset, 100);
        let local =
            local::read_local_header(&mut Cursor::new(&bytes), offset).expect("local header");
        assert_eq!(local.name.as_slice(), b"a.txt");
    }

    #[test]
    fn zip64_end_record_is_used() {
        let mut out: Vec<u8> = Vec::new();
        let name = b"big.txt";
        let data = b"hello";

        // Local header and data for the single stored entry.
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&45u16.to_le_bytes()); // version needed: 4.5
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // method: stored
        out.extend_from_slice(&0u16.to_le_bytes()); // time
        out.extend_from_slice(&0x21u16.to_le_bytes()); // date
        out.extend_from_slice(&0u32.to_le_bytes()); // crc32
        out.extend_from_slice(&5u32.to_le_bytes());
        out.extend_from_slice(&5u32.to_le_bytes());
        out.extend_from_slice(&u16::try_from(name.len()).expect("fits").to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra length
        out.extend_from_slice(name);
        out.extend_from_slice(data);

        // Central entry: sizes and offset saturated, ZIP64 extra carries them.
        let cd_start = u64::try_from(out.len()).expect("fits");
        out.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        out.extend_from_slice(&45u16.to_le_bytes()); // version made by
        out.extend_from_slice(&45u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // method
        out.extend_from_slice(&0u16.to_le_bytes()); // time
        out.extend_from_slice(&0x21u16.to_le_bytes()); // date
        out.extend_from_slice(&0u32.to_le_bytes()); // crc32
        out.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes()); // compressed size
        out.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes()); // uncompressed size
        out.extend_from_slice(&u16::try_from(name.len()).expect("fits").to_le_bytes());
        out.extend_from_slice(&28u16.to_le_bytes()); // extra length
        out.extend_from_slice(&0u16.to_le_bytes()); // comment length
        out.extend_from_slice(&0u16.to_le_bytes()); // disk start
        out.extend_from_slice(&0u16.to_le_bytes()); // internal attributes
        out.extend_from_slice(&0u32.to_le_bytes()); // external attributes
        out.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes()); // local header offset
        out.extend_from_slice(name);
        out.extend_from_slice(&0x0001u16.to_le_bytes()); // ZIP64 extra
        out.extend_from_slice(&24u16.to_le_bytes());
        out.extend_from_slice(&5u64.to_le_bytes()); // uncompressed size
        out.extend_from_slice(&5u64.to_le_bytes()); // compressed size
        out.extend_from_slice(&0u64.to_le_bytes()); // local header offset

        let cd_size = u64::try_from(out.len()).expect("fits") - cd_start;

        // ZIP64 end of central directory record, its locator, then the
        // saturated classic end record.
        let zip64_offset = u64::try_from(out.len()).expect("fits");
        out.extend_from_slice(&0x0606_4b50u32.to_le_bytes());
        out.extend_from_slice(&44u64.to_le_bytes());
        out.extend_from_slice(&45u16.to_le_bytes()); // version made by
        out.extend_from_slice(&45u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u32.to_le_bytes()); // this disk
        out.extend_from_slice(&0u32.to_le_bytes()); // disk with the directory
        out.extend_from_slice(&1u64.to_le_bytes()); // entries on this disk
        out.extend_from_slice(&1u64.to_le_bytes()); // entries in total
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_start.to_le_bytes());

        out.extend_from_slice(&0x0706_4b50u32.to_le_bytes()); // locator
        out.extend_from_slice(&0u32.to_le_bytes()); // disk with the ZIP64 record
        out.extend_from_slice(&zip64_offset.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes()); // total disks

        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // this disk
        out.extend_from_slice(&0u16.to_le_bytes()); // disk with the directory
        out.extend_from_slice(&u16::MAX.to_le_bytes());
        out.extend_from_slice(&u16::MAX.to_le_bytes());
        out.extend_from_slice(&u32::MAX.to_le_bytes());
        out.extend_from_slice(&u32::MAX.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // comment length

        let archive = dir(&out);
        assert_eq!(archive.entry_count_declared, 1);
        assert_eq!(archive.entries.len(), 1);
        assert_eq!(archive.prefix_bytes, 0);
        assert_eq!(archive.cd_offset, cd_start);
        assert_eq!(archive.cd_size, cd_size);
        assert!(archive.warnings.is_empty(), "{:?}", archive.warnings);

        let entry = archive.entries.first().expect("one entry");
        assert_eq!(entry.name.as_slice(), name);
        assert_eq!(entry.compressed_size, 5);
        assert_eq!(entry.uncompressed_size, 5);
        assert_eq!(entry.local_header_offset, 0);

        let local = local::read_local_header(&mut Cursor::new(&out), 0).expect("local header");
        assert_eq!(local.name.as_slice(), name);
        assert_eq!(local.data_start, 37);
    }

    #[test]
    fn missing_zip64_extra_is_a_warning() {
        let mut bytes = build_stored(&[("a.txt", b"alpha\n")]);
        // Saturate the two size fields of the first central header without
        // adding a ZIP64 extra field.
        let cd = bytes
            .windows(4)
            .position(|window| window == 0x0201_4b50u32.to_le_bytes())
            .expect("central header");
        bytes
            .get_mut(cd + 20..cd + 24)
            .expect("compressed size")
            .copy_from_slice(&u32::MAX.to_le_bytes());
        bytes
            .get_mut(cd + 24..cd + 28)
            .expect("uncompressed size")
            .copy_from_slice(&u32::MAX.to_le_bytes());

        let archive = dir(&bytes);
        assert_eq!(names(&archive), &["a.txt"]);
        assert!(
            archive
                .warnings
                .contains(&Warning::MissingZip64Extra { entry: 0 })
        );
        let entry = archive.entries.first().expect("one entry");
        assert_eq!(entry.compressed_size, u64::from(u32::MAX));
        assert_eq!(entry.uncompressed_size, u64::from(u32::MAX));
    }

    #[test]
    fn malformed_extra_is_a_warning() {
        let mut extra = Vec::new();
        extra.extend_from_slice(&extra::EXT_TIMESTAMP.to_le_bytes());
        extra.extend_from_slice(&9u16.to_le_bytes()); // claims 9 bytes, holds none
        let bytes = build_stored_with(&[("a.txt", b"alpha\n")], &extra);

        let archive = dir(&bytes);
        assert_eq!(names(&archive), &["a.txt"]);
        assert!(
            archive.warnings.contains(&Warning::MalformedExtra {
                entry: 0,
                offset_in_extra: 0
            }),
            "{:?}",
            archive.warnings
        );
    }

    #[test]
    fn robustness_no_panic() {
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut cases = 0u64;
        for (name, _) in ALL
            .iter()
            .chain(std::iter::once(&("not-a-zip.zip", &[][..])))
        {
            let original = fixture(name);
            for len in 0..=original.len() {
                let bytes = original.get(..len).expect("prefix");
                check_never_panics(bytes, name);
                cases += 1;
            }
            for _ in 0..2000 {
                let mut bytes = original.clone();
                if !bytes.is_empty() {
                    let position = (next_random(&mut state) % bytes.len() as u64) as usize;
                    let value = (next_random(&mut state) % 255 + 1) as u8;
                    if let Some(byte) = bytes.get_mut(position) {
                        *byte ^= value;
                    }
                }
                check_never_panics(&bytes, name);
                cases += 1;
            }
        }
        assert!(cases > 0);
        println!("robustness cases: {cases}");
    }

    /// Parse the bytes; every local header the directory points at is read
    /// too. Nothing here asserts: the point is that none of it panics.
    fn check_never_panics(bytes: &[u8], name: &str) {
        let Ok(archive) = read_directory(&mut Cursor::new(bytes)) else {
            return;
        };
        for entry in &archive.entries {
            let offset = i128::from(entry.local_header_offset) + i128::from(archive.prefix_bytes);
            if offset < 0 {
                continue;
            }
            let offset = u64::try_from(offset).unwrap_or(u64::MAX);
            let _ = local::read_local_header(&mut Cursor::new(bytes), offset);
        }
        let _ = name;
    }

    fn next_random(state: &mut u64) -> u64 {
        let mut value = *state;
        value ^= value << 13;
        value ^= value >> 7;
        value ^= value << 17;
        *state = value;
        value
    }
}
