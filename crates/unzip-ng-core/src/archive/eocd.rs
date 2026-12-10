//! The end of central directory record (and its ZIP64 companions): the thing
//! that makes a file a zip.
//!
//! The record sits at the very end of the archive, followed only by an optional
//! comment, so it is found by scanning backwards. Its comment length is the one
//! field that says how far the record is from the end of the file.

use std::io::{Read, Seek, SeekFrom};

use super::{ArchiveError, io_error, u16_at, u32_at, u64_at};

/// Signature of the classic end of central directory record.
pub const EOCD_SIG: u32 = 0x0605_4b50;
/// Signature of the ZIP64 end of central directory locator.
pub const ZIP64_LOCATOR_SIG: u32 = 0x0706_4b50;
/// Signature of the ZIP64 end of central directory record.
pub const ZIP64_EOCD_SIG: u32 = 0x0606_4b50;

/// Size of the classic record up to and including the comment length field.
const EOCD_LEN: usize = 22;
/// Size of the ZIP64 locator.
const LOCATOR_LEN: usize = 20;
/// Size of the ZIP64 record: 12 byte prefix and 44 bytes of fields.
const ZIP64_LEN: usize = 56;
/// The largest comment the classic record can describe.
const MAX_COMMENT: u64 = 65535;

/// The classic end of central directory record, comment included.
#[derive(Debug, Clone)]
pub struct Eocd {
    /// Where the signature is in the file.
    pub offset: u64,
    pub disk_number: u16,
    pub cd_disk: u16,
    pub entries_this_disk: u16,
    pub entries_total: u16,
    pub cd_size: u32,
    pub cd_offset: u32,
    /// The comment bytes as they are present in the file: fewer than
    /// `comment_len_declared` when the file was cut after the record.
    pub comment: Vec<u8>,
    /// The comment length the record itself declares, which a truncated file
    /// makes larger than [`Eocd::comment`].
    pub comment_len_declared: u16,
}

/// The ZIP64 end of central directory record.
#[derive(Debug, Clone)]
pub struct Zip64Eocd {
    /// Where the signature is in the file.
    pub offset: u64,
    pub disk_number: u32,
    pub cd_disk: u32,
    pub entries_this_disk: u64,
    pub entries_total: u64,
    pub cd_size: u64,
    pub cd_offset: u64,
}

/// Find the classic end of central directory record.
///
/// Only the last `65535 + 22` bytes can hold it. A candidate whose comment
/// length accounts for exactly the bytes up to the end of the file wins.
/// Failing that, the candidate nearest the end of the file is used even when
/// it declares more comment bytes than the file holds: Info-ZIP reads such an
/// archive and prints "zipfile comment truncated", so the comment is cut to
/// what is there and [`Eocd::comment_len_declared`] keeps the claim.
pub fn find_eocd<R: Read + Seek>(r: &mut R) -> Result<Eocd, ArchiveError> {
    let file_len = r.seek(SeekFrom::End(0))?;
    if file_len < EOCD_LEN as u64 {
        return Err(ArchiveError::NotZip);
    }
    let window_len = file_len.min(MAX_COMMENT.saturating_add(EOCD_LEN as u64));
    let window_start = file_len - window_len;
    r.seek(SeekFrom::Start(window_start))?;
    let mut buffer = vec![0u8; usize::try_from(window_len).unwrap_or(EOCD_LEN)];
    r.read_exact(&mut buffer)
        .map_err(|err| io_error(err, "end of central directory record"))?;

    let mut fallback: Option<usize> = None;
    let last = buffer.len() - EOCD_LEN;
    for index in (0..=last).rev() {
        if u32_at(&buffer, index) != Some(EOCD_SIG) {
            continue;
        }
        let declared = usize::from(u16_at(&buffer, index + 20).unwrap_or(0));
        let remaining = buffer.len() - (index + EOCD_LEN);
        if declared == remaining {
            return Ok(parse(&buffer, index, window_start, declared));
        }
        // Scanning backwards, so the first candidate here is the nearest to
        // the end of the file. A declared length above `remaining` is not a
        // reason to reject it: it is a truncated comment, not a bad record.
        if fallback.is_none() {
            fallback = Some(index);
        }
    }
    match fallback {
        Some(index) => {
            let declared = usize::from(u16_at(&buffer, index + 20).unwrap_or(0));
            let remaining = buffer.len() - (index + EOCD_LEN);
            Ok(parse(&buffer, index, window_start, declared.min(remaining)))
        }
        None => Err(ArchiveError::NotZip),
    }
}

/// Read the fields of an already located classic record.
fn parse(buffer: &[u8], index: usize, window_start: u64, comment_len: usize) -> Eocd {
    let field = |offset: usize| u16_at(buffer, index + offset).unwrap_or(0);
    let comment_start = index + EOCD_LEN;
    let comment = buffer
        .get(comment_start..comment_start.saturating_add(comment_len))
        .unwrap_or(&[])
        .to_vec();
    Eocd {
        offset: window_start.saturating_add(index as u64),
        disk_number: field(4),
        cd_disk: field(6),
        entries_this_disk: field(8),
        entries_total: field(10),
        cd_size: u32_at(buffer, index + 12).unwrap_or(0),
        cd_offset: u32_at(buffer, index + 16).unwrap_or(0),
        comment,
        comment_len_declared: field(20),
    }
}

/// Read the ZIP64 end of central directory record, when there is one.
///
/// The locator sits in the 20 bytes before the classic record and names the
/// record's offset. An SFX stub or a concatenated file moves the record
/// without moving the locator's declared offset, so when no signature is at
/// that offset the record directly before the locator is tried as well.
pub fn read_zip64<R: Read + Seek>(
    r: &mut R,
    eocd_offset: u64,
) -> Result<Option<Zip64Eocd>, ArchiveError> {
    let Some(locator_offset) = eocd_offset.checked_sub(LOCATOR_LEN as u64) else {
        return Ok(None);
    };
    r.seek(SeekFrom::Start(locator_offset))?;
    let mut locator = [0u8; LOCATOR_LEN];
    match r.read_exact(&mut locator) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(err) => return Err(ArchiveError::Io(err)),
    }
    if u32_at(&locator, 0) != Some(ZIP64_LOCATOR_SIG) {
        return Ok(None);
    }
    let declared_offset = u64_at(&locator, 8).unwrap_or(0);

    let mut record_offset = declared_offset;
    if !has_signature(r, record_offset, ZIP64_EOCD_SIG)? {
        let fallback = eocd_offset
            .checked_sub(LOCATOR_LEN as u64)
            .and_then(|value| value.checked_sub(ZIP64_LEN as u64));
        match fallback {
            Some(offset) if has_signature(r, offset, ZIP64_EOCD_SIG)? => record_offset = offset,
            _ => {
                return Err(ArchiveError::Invalid {
                    what: "no ZIP64 end of central directory record at its locator",
                });
            }
        }
    }

    r.seek(SeekFrom::Start(record_offset))?;
    let mut record = [0u8; ZIP64_LEN];
    r.read_exact(&mut record)
        .map_err(|err| io_error(err, "ZIP64 end of central directory record"))?;
    Ok(Some(Zip64Eocd {
        offset: record_offset,
        disk_number: u32_at(&record, 16).unwrap_or(0),
        cd_disk: u32_at(&record, 20).unwrap_or(0),
        entries_this_disk: u64_at(&record, 24).unwrap_or(0),
        entries_total: u64_at(&record, 32).unwrap_or(0),
        cd_size: u64_at(&record, 40).unwrap_or(0),
        cd_offset: u64_at(&record, 48).unwrap_or(0),
    }))
}

/// Does the file carry `expected` at `offset`? A short file says no.
///
/// The length is asked for before seeking: a reader backed by a real file
/// rejects an offset past its end with `EINVAL` rather than with a short read,
/// and a bogus offset in a ZIP64 locator must come out as a missing record, not
/// as an i/o error.
fn has_signature<R: Read + Seek>(
    r: &mut R,
    offset: u64,
    expected: u32,
) -> Result<bool, ArchiveError> {
    let file_len = r.seek(SeekFrom::End(0))?;
    if offset.checked_add(4).is_none_or(|end| end > file_len) {
        return Ok(false);
    }
    r.seek(SeekFrom::Start(offset))?;
    let mut buffer = [0u8; 4];
    match r.read_exact(&mut buffer) {
        Ok(()) => Ok(u32::from_le_bytes(buffer) == expected),
        Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof => Ok(false),
        Err(err) => Err(ArchiveError::Io(err)),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn bytes_of(comment_len: usize) -> Vec<u8> {
        let mut out = vec![0u8; 10];
        out.extend_from_slice(&EOCD_SIG.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // this disk
        out.extend_from_slice(&0u16.to_le_bytes()); // disk with the directory
        out.extend_from_slice(&3u16.to_le_bytes()); // entries on this disk
        out.extend_from_slice(&3u16.to_le_bytes()); // entries in total
        out.extend_from_slice(&120u32.to_le_bytes()); // directory size
        out.extend_from_slice(&10u32.to_le_bytes()); // directory offset
        out.extend_from_slice(&u16::try_from(comment_len).expect("fits").to_le_bytes());
        out
    }

    #[test]
    fn classic_record_is_found() {
        let mut bytes = bytes_of(0);
        let record_at = bytes.len() - 22;
        bytes.extend_from_slice(b"a comment");
        // The declared comment length is zero while nine bytes follow it, so
        // this is the fallback candidate rather than the exact one.
        let eocd = find_eocd(&mut Cursor::new(&bytes)).expect("record");
        assert_eq!(eocd.offset, record_at as u64);
        assert_eq!(eocd.entries_total, 3);
        assert_eq!(eocd.cd_size, 120);
        assert_eq!(eocd.cd_offset, 10);
        assert!(eocd.comment.is_empty());

        let mut bytes = bytes_of(9);
        bytes.extend_from_slice(b"a comment");
        let eocd = find_eocd(&mut Cursor::new(&bytes)).expect("record");
        assert_eq!(eocd.comment.as_slice(), b"a comment");
    }

    #[test]
    fn a_comment_longer_than_the_file_is_cut() {
        // The record claims 65535 comment bytes while the file holds 10: the
        // record is still the end record, and the comment is what is there.
        let mut bytes = bytes_of(0);
        let record_at = bytes.len() - 22;
        bytes
            .get_mut(record_at + 20..record_at + 22)
            .expect("comment length")
            .copy_from_slice(&u16::MAX.to_le_bytes());
        bytes.extend_from_slice(b"0123456789");

        let eocd = find_eocd(&mut Cursor::new(&bytes)).expect("record");
        assert_eq!(eocd.offset, record_at as u64);
        assert_eq!(eocd.comment.as_slice(), b"0123456789");
        assert_eq!(eocd.comment_len_declared, u16::MAX);
        assert_eq!(eocd.entries_total, 3);
    }

    #[test]
    fn short_files_are_not_zip() {
        let bytes = bytes_of(0);
        let short = bytes.get(..21).expect("21 bytes");
        assert!(matches!(
            find_eocd(&mut Cursor::new(short)),
            Err(ArchiveError::NotZip)
        ));
        assert!(matches!(
            find_eocd(&mut Cursor::new(Vec::new())),
            Err(ArchiveError::NotZip)
        ));
    }

    #[test]
    fn zip64_is_absent_without_a_locator() {
        let bytes = bytes_of(0);
        let record_at = bytes.len() - 22;
        let eocd = find_eocd(&mut Cursor::new(&bytes)).expect("record");
        assert_eq!(eocd.offset, record_at as u64);
        assert!(
            read_zip64(&mut Cursor::new(&bytes), eocd.offset)
                .expect("read")
                .is_none()
        );
    }
}
