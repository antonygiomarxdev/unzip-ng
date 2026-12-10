//! One member of the central directory: every field the archive stores about
//! it, before anything is interpreted.

use std::io::Read;

use super::{ArchiveError, Warning, extra, u16_at, u32_at};

/// Signature of a central directory file header.
pub const CENTRAL_SIG: u32 = 0x0201_4b50;

/// Bytes of a central header before the name, extra field and comment.
const FIXED_LEN: usize = 46;

/// A central directory entry, in the order the bytes appear on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CentralEntry {
    pub version_made_by: u16,
    pub version_needed: u16,
    pub flags: u16,
    pub method: u16,
    pub dos_time: u16,
    pub dos_date: u16,
    pub crc32: u32,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub disk_start: u32,
    pub internal_attrs: u16,
    pub external_attrs: u32,
    /// Offset of the local file header as stored in the archive, after any
    /// ZIP64 resolution.
    ///
    /// This is **not** a file position: when bytes sit in front of the archive
    /// (`Directory::prefix_bytes != 0`) callers add `prefix_bytes` before they
    /// seek, since the archive itself was written as if it started at 0.
    pub local_header_offset: u64,
    pub name: Vec<u8>,
    pub extra: Vec<u8>,
    pub comment: Vec<u8>,
    /// The real file position of this header.
    pub header_offset: u64,
}

/// Read one central directory entry, leaving the reader after its comment.
///
/// `index` is the entry's zero-based position in the directory, used only to
/// name the entry in a [`Warning`]. Values the entry stores as `0xFFFFFFFF`
/// or `0xFFFF` are taken from the ZIP64 extra field when it is there and is
/// long enough; otherwise the 32-bit value stands and a warning says so.
pub fn read_central_entry<R: Read>(
    r: &mut R,
    index: usize,
    header_offset: u64,
    warnings: &mut Vec<Warning>,
) -> Result<CentralEntry, ArchiveError> {
    let fixed = super::read_fixed::<FIXED_LEN, R>(r, "central directory header")?;
    if u32_at(&fixed, 0) != Some(CENTRAL_SIG) {
        return Err(ArchiveError::BadSignature {
            offset: header_offset,
            expected: CENTRAL_SIG,
        });
    }
    let name_len = usize::from(u16_at(&fixed, 28).unwrap_or(0));
    let extra_len = usize::from(u16_at(&fixed, 30).unwrap_or(0));
    let comment_len = usize::from(u16_at(&fixed, 32).unwrap_or(0));

    let name = super::read_vec(r, name_len, "central directory file name")?;
    let extra_bytes = super::read_vec(r, extra_len, "central directory extra field")?;
    let comment = super::read_vec(r, comment_len, "central directory file comment")?;

    let mut compressed_size = u64::from(u32_at(&fixed, 20).unwrap_or(0));
    let mut uncompressed_size = u64::from(u32_at(&fixed, 24).unwrap_or(0));
    let mut disk_start = u32::from(u16_at(&fixed, 34).unwrap_or(0));
    let mut local_header_offset = u64::from(u32_at(&fixed, 42).unwrap_or(0));

    let (fields, malformed) = extra::parse_extra(&extra_bytes);
    if let Some(offset_in_extra) = malformed {
        warnings.push(Warning::MalformedExtra {
            entry: index,
            offset_in_extra,
        });
    }

    let need_uncompressed = uncompressed_size == u64::from(u32::MAX);
    let need_compressed = compressed_size == u64::from(u32::MAX);
    let need_offset = local_header_offset == u64::from(u32::MAX);
    let need_disk = disk_start == u32::from(u16::MAX);
    if need_uncompressed || need_compressed || need_offset || need_disk {
        let zip64 = fields
            .iter()
            .find(|field| field.id == extra::ZIP64)
            .and_then(|field| {
                extra::zip64(
                    field.data,
                    need_uncompressed,
                    need_compressed,
                    need_offset,
                    need_disk,
                )
            });
        match zip64 {
            Some(zip64) => {
                if let Some(value) = zip64.uncompressed_size {
                    uncompressed_size = value;
                }
                if let Some(value) = zip64.compressed_size {
                    compressed_size = value;
                }
                if let Some(value) = zip64.local_header_offset {
                    local_header_offset = value;
                }
                if let Some(value) = zip64.disk_start {
                    disk_start = value;
                }
            }
            None => warnings.push(Warning::MissingZip64Extra { entry: index }),
        }
    }

    Ok(CentralEntry {
        version_made_by: u16_at(&fixed, 4).unwrap_or(0),
        version_needed: u16_at(&fixed, 6).unwrap_or(0),
        flags: u16_at(&fixed, 8).unwrap_or(0),
        method: u16_at(&fixed, 10).unwrap_or(0),
        dos_time: u16_at(&fixed, 12).unwrap_or(0),
        dos_date: u16_at(&fixed, 14).unwrap_or(0),
        crc32: u32_at(&fixed, 16).unwrap_or(0),
        compressed_size,
        uncompressed_size,
        disk_start,
        internal_attrs: u16_at(&fixed, 36).unwrap_or(0),
        external_attrs: u32_at(&fixed, 38).unwrap_or(0),
        local_header_offset,
        name,
        extra: extra_bytes,
        comment,
        header_offset,
    })
}
