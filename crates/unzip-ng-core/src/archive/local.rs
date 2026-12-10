//! The local file header that sits in front of each member's data.

use std::io::{Read, Seek, SeekFrom};

use super::{ArchiveError, extra, u16_at, u32_at};

/// Signature of a local file header.
pub const LOCAL_SIG: u32 = 0x0403_4b50;

/// Bytes of a local header before the name and extra field.
const FIXED_LEN: usize = 30;

/// A local file header, plus where the member's data starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalHeader {
    /// The real file position this header was read from.
    pub header_offset: u64,
    pub version_needed: u16,
    pub flags: u16,
    pub method: u16,
    pub dos_time: u16,
    pub dos_date: u16,
    pub crc32: u32,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub name: Vec<u8>,
    pub extra: Vec<u8>,
    /// The first byte of the member's data.
    pub data_start: u64,
}

/// Read the local header at `offset`.
///
/// Sizes stored as `0xFFFFFFFF` come from a ZIP64 extra field when it is there
/// and long enough; without one the 32-bit value stands as written.
pub fn read_local_header<R: Read + Seek>(
    r: &mut R,
    offset: u64,
) -> Result<LocalHeader, ArchiveError> {
    r.seek(SeekFrom::Start(offset))?;
    let fixed = super::read_fixed::<FIXED_LEN, R>(r, "local file header")?;
    if u32_at(&fixed, 0) != Some(LOCAL_SIG) {
        return Err(ArchiveError::BadSignature {
            offset,
            expected: LOCAL_SIG,
        });
    }
    let name_len = usize::from(u16_at(&fixed, 26).unwrap_or(0));
    let extra_len = usize::from(u16_at(&fixed, 28).unwrap_or(0));

    let name = super::read_vec(r, name_len, "local file name")?;
    let extra_bytes = super::read_vec(r, extra_len, "local extra field")?;

    let mut compressed_size = u64::from(u32_at(&fixed, 18).unwrap_or(0));
    let mut uncompressed_size = u64::from(u32_at(&fixed, 22).unwrap_or(0));
    let need_uncompressed = uncompressed_size == u64::from(u32::MAX);
    let need_compressed = compressed_size == u64::from(u32::MAX);
    if need_uncompressed || need_compressed {
        let (fields, _) = extra::parse_extra(&extra_bytes);
        let zip64 = fields
            .iter()
            .find(|field| field.id == extra::ZIP64)
            .and_then(|field| {
                extra::zip64(field.data, need_uncompressed, need_compressed, false, false)
            });
        if let Some(zip64) = zip64 {
            if let Some(value) = zip64.uncompressed_size {
                uncompressed_size = value;
            }
            if let Some(value) = zip64.compressed_size {
                compressed_size = value;
            }
        }
    }

    let data_start = offset
        .checked_add(FIXED_LEN as u64)
        .and_then(|value| value.checked_add(name_len as u64))
        .and_then(|value| value.checked_add(extra_len as u64))
        .ok_or(ArchiveError::Invalid {
            what: "local file header offset overflows",
        })?;

    Ok(LocalHeader {
        header_offset: offset,
        version_needed: u16_at(&fixed, 4).unwrap_or(0),
        flags: u16_at(&fixed, 6).unwrap_or(0),
        method: u16_at(&fixed, 8).unwrap_or(0),
        dos_time: u16_at(&fixed, 10).unwrap_or(0),
        dos_date: u16_at(&fixed, 12).unwrap_or(0),
        crc32: u32_at(&fixed, 14).unwrap_or(0),
        compressed_size,
        uncompressed_size,
        name,
        extra: extra_bytes,
        data_start,
    })
}
