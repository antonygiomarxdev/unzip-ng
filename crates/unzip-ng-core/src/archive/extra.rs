//! Extra fields: the open-ended tail of a header, a run of
//! `(id, size, data)` records whose meaning depends on the id.
//!
//! Nothing here decodes a name or a time to text; the fields are handed on as
//! raw bytes, so the layers above decide what to make of them.

/// The ZIP64 extended information field.
pub const ZIP64: u16 = 0x0001;
/// The Unicode path field: a UTF-8 name and the CRC of the name it replaces.
pub const UNICODE_PATH: u16 = 0x7075;
/// The extended timestamp field.
pub const EXT_TIMESTAMP: u16 = 0x5455;
/// The Unix uid/gid field.
pub const UNIX_IDS: u16 = 0x7875;

use super::{i32_at, u16_at, u32_at, u64_at};

/// One extra field, borrowing the bytes it was parsed from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtraField<'a> {
    pub id: u16,
    pub data: &'a [u8],
}

/// Walk `extra` into its fields.
///
/// A field whose data runs past the end of the area stops the walk: the fields
/// before it are returned with the offset of the bad field's header. This never
/// fails an archive; a caller turns the offset into a warning.
pub fn parse_extra(extra: &[u8]) -> (Vec<ExtraField<'_>>, Option<usize>) {
    let mut fields = Vec::new();
    let mut position = 0usize;
    while position < extra.len() {
        let header = match extra.get(position..position.saturating_add(4)) {
            Some(header) => header,
            // Fewer than four bytes are left: no complete field header.
            None => return (fields, Some(position)),
        };
        let id = u16_at(header, 0).unwrap_or(0);
        let size = usize::from(u16_at(header, 2).unwrap_or(0));
        let start = position.saturating_add(4);
        let Some(data) = extra.get(start..start.saturating_add(size)) else {
            return (fields, Some(position));
        };
        fields.push(ExtraField { id, data });
        position = start.saturating_add(size);
    }
    (fields, None)
}

/// The sizes a ZIP64 field carries, in the order the field lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Zip64Extra {
    pub uncompressed_size: Option<u64>,
    pub compressed_size: Option<u64>,
    pub local_header_offset: Option<u64>,
    pub disk_start: Option<u32>,
}

/// Read the ZIP64 field's data.
///
/// The field holds only the values that were saturated in the header, in the
/// order uncompressed size, compressed size, offset, disk, so the `need_*`
/// flags have to be the ones the header asked for. `None` means the data ends
/// before the last requested value.
pub fn zip64(
    data: &[u8],
    need_uncompressed: bool,
    need_compressed: bool,
    need_offset: bool,
    need_disk: bool,
) -> Option<Zip64Extra> {
    let mut position = 0usize;
    let mut zip64 = Zip64Extra {
        uncompressed_size: None,
        compressed_size: None,
        local_header_offset: None,
        disk_start: None,
    };
    if need_uncompressed {
        zip64.uncompressed_size = Some(u64_at(data, position)?);
        position = position.checked_add(8)?;
    }
    if need_compressed {
        zip64.compressed_size = Some(u64_at(data, position)?);
        position = position.checked_add(8)?;
    }
    if need_offset {
        zip64.local_header_offset = Some(u64_at(data, position)?);
        position = position.checked_add(8)?;
    }
    if need_disk {
        zip64.disk_start = Some(u32_at(data, position)?);
    }
    Some(zip64)
}

/// The raw UTF-8 name stored in a Unicode path field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnicodePath<'a> {
    pub version: u8,
    pub name_crc32: u32,
    pub name: &'a [u8],
}

/// Read a Unicode path field's data.
pub fn unicode_path(data: &[u8]) -> Option<UnicodePath<'_>> {
    Some(UnicodePath {
        version: *data.first()?,
        name_crc32: u32_at(data, 1)?,
        name: data.get(5..)?,
    })
}

/// The times an extended timestamp field carries. Each one is present only
/// when its flag bit is set and the field holds four more bytes for it: the
/// central directory copy has the modification time alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtTimestamp {
    pub flags: u8,
    pub mtime: Option<i32>,
    pub atime: Option<i32>,
    pub ctime: Option<i32>,
}

const MTIME: u8 = 0x01;
const ATIME: u8 = 0x02;
const CTIME: u8 = 0x04;

/// Read an extended timestamp field's data.
pub fn extended_timestamp(data: &[u8]) -> Option<ExtTimestamp> {
    let flags = *data.first()?;
    let mut position = 1usize;
    let mut mtime = None;
    let mut atime = None;
    let mut ctime = None;
    if flags & MTIME != 0
        && let Some(value) = i32_at(data, position)
    {
        mtime = Some(value);
        position = position.checked_add(4)?;
    }
    if flags & ATIME != 0
        && let Some(value) = i32_at(data, position)
    {
        atime = Some(value);
        position = position.checked_add(4)?;
    }
    if flags & CTIME != 0 {
        ctime = i32_at(data, position);
    }
    Some(ExtTimestamp {
        flags,
        mtime,
        atime,
        ctime,
    })
}

/// The owner of a member, as stored in a Unix ids field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnixIds {
    pub version: u8,
    pub uid: u64,
    pub gid: u64,
}

/// Read a Unix ids field's data. The ids are one to eight bytes wide each.
pub fn unix_ids(data: &[u8]) -> Option<UnixIds> {
    let version = *data.first()?;
    let mut position = 1usize;

    let uid_size = usize::from(*data.get(position)?);
    position = position.checked_add(1)?;
    let uid = little_endian_uint(data.get(position..position.checked_add(uid_size)?)?)?;
    position = position.checked_add(uid_size)?;

    let gid_size = usize::from(*data.get(position)?);
    position = position.checked_add(1)?;
    let gid = little_endian_uint(data.get(position..position.checked_add(gid_size)?)?)?;

    Some(UnixIds { version, uid, gid })
}

/// A little-endian unsigned integer of one to eight bytes.
fn little_endian_uint(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() || bytes.len() > 8 {
        return None;
    }
    let mut value = 0u64;
    for (index, byte) in bytes.iter().enumerate() {
        value |= u64::from(*byte) << (8 * index);
    }
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zip64_payload() -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(&0x1122_3344u64.to_le_bytes());
        data.extend_from_slice(&0x5566_7788u64.to_le_bytes());
        data.extend_from_slice(&9u64.to_le_bytes());
        data.extend_from_slice(&7u32.to_le_bytes());
        data
    }

    #[test]
    fn zip64_reads_the_requested_fields_in_order() {
        let data = zip64_payload();

        let all = zip64(&data, true, true, true, true).expect("all four");
        assert_eq!(all.uncompressed_size, Some(0x1122_3344));
        assert_eq!(all.compressed_size, Some(0x5566_7788));
        assert_eq!(all.local_header_offset, Some(9));
        assert_eq!(all.disk_start, Some(7));

        // A field carries only what was saturated: an offset-only field is
        // eight bytes, not twenty-eight.
        let offset_only = zip64(&9u64.to_le_bytes(), false, false, true, false).expect("offset");
        assert_eq!(offset_only.local_header_offset, Some(9));
        assert_eq!(offset_only.uncompressed_size, None);
        assert_eq!(offset_only.compressed_size, None);
        assert_eq!(offset_only.disk_start, None);

        let disk_only = zip64(&7u32.to_le_bytes(), false, false, false, true).expect("disk");
        assert_eq!(disk_only.disk_start, Some(7));
        assert_eq!(disk_only.local_header_offset, None);
    }

    #[test]
    fn zip64_needs_enough_bytes() {
        let data = zip64_payload();
        // The offset sits at 16 and needs eight bytes.
        assert!(zip64(&data, true, true, true, false).is_some());
        assert!(zip64(&data[..23], true, true, true, false).is_none());
        assert!(zip64(&[], false, false, true, false).is_none());
        assert!(zip64(&[0u8; 3], true, false, false, false).is_none());
    }

    #[test]
    fn unicode_path_keeps_the_raw_name() {
        let mut data = vec![1u8];
        data.extend_from_slice(&0xDEAD_BEEFu32.to_le_bytes());
        data.extend_from_slice("naïve".as_bytes());
        let path = unicode_path(&data).expect("unicode path");
        assert_eq!(path.version, 1);
        assert_eq!(path.name_crc32, 0xDEAD_BEEF);
        assert_eq!(path.name, "naïve".as_bytes());

        let short = data.get(..4).expect("four bytes");
        assert!(unicode_path(short).is_none());
        assert!(unicode_path(&[]).is_none());
    }

    #[test]
    fn extended_timestamp_reads_the_present_times() {
        let mut data = vec![0x03u8]; // mtime and atime
        data.extend_from_slice(&1_600_000_000i32.to_le_bytes());
        data.extend_from_slice(&1_600_000_100i32.to_le_bytes());
        let stamp = extended_timestamp(&data).expect("timestamp");
        assert_eq!(stamp.flags, 3);
        assert_eq!(stamp.mtime, Some(1_600_000_000));
        assert_eq!(stamp.atime, Some(1_600_000_100));
        assert_eq!(stamp.ctime, None);

        // The central directory copy says mtime and atime but holds mtime only.
        let mut central = vec![0x03u8];
        central.extend_from_slice(&1_600_000_000i32.to_le_bytes());
        let stamp = extended_timestamp(&central).expect("central timestamp");
        assert_eq!(stamp.mtime, Some(1_600_000_000));
        assert_eq!(stamp.atime, None);
        assert_eq!(stamp.ctime, None);

        // All three, with a negative time.
        let mut all = vec![0x07u8];
        all.extend_from_slice(&(-1_600_000_000i32).to_le_bytes());
        all.extend_from_slice(&2i32.to_le_bytes());
        all.extend_from_slice(&3i32.to_le_bytes());
        let stamp = extended_timestamp(&all).expect("all times");
        assert_eq!(stamp.mtime, Some(-1_600_000_000));
        assert_eq!(stamp.atime, Some(2));
        assert_eq!(stamp.ctime, Some(3));

        assert!(extended_timestamp(&[]).is_none());
    }

    #[test]
    fn unix_ids_read_variable_width_ids() {
        let data = [1u8, 4, 0x10, 0x27, 0, 0, 4, 0x10, 0x27, 0, 0];
        let ids = unix_ids(&data).expect("unix ids");
        assert_eq!(ids.version, 1);
        assert_eq!(ids.uid, 10_000);
        assert_eq!(ids.gid, 10_000);

        // One-byte ids are allowed; zero, nine and a short field are not.
        let narrow = [1u8, 1, 3, 1, 4];
        let ids = unix_ids(&narrow).expect("narrow ids");
        assert_eq!(ids.uid, 3);
        assert_eq!(ids.gid, 4);
        assert!(unix_ids(&[1, 0, 0, 1, 0]).is_none());
        assert!(unix_ids(&[1, 9, 0, 1, 0]).is_none());
        assert!(unix_ids(&[1, 4, 0, 0]).is_none());
        assert!(unix_ids(&[]).is_none());
    }

    #[test]
    fn parse_extra_walks_the_fields() {
        let mut extra = Vec::new();
        extra.extend_from_slice(&EXT_TIMESTAMP.to_le_bytes());
        extra.extend_from_slice(&2u16.to_le_bytes());
        extra.extend_from_slice(&[0xAA, 0xBB]);
        extra.extend_from_slice(&UNIX_IDS.to_le_bytes());
        extra.extend_from_slice(&3u16.to_le_bytes());
        extra.extend_from_slice(&[1, 2, 3]);

        let (fields, malformed) = parse_extra(&extra);
        assert_eq!(malformed, None);
        assert_eq!(fields.len(), 2);
        assert_eq!(fields.first().map(|field| field.id), Some(EXT_TIMESTAMP));
        assert_eq!(
            fields.first().map(|field| field.data),
            Some([0xAA, 0xBB].as_slice())
        );
        assert_eq!(fields.last().map(|field| field.id), Some(UNIX_IDS));
        assert_eq!(
            fields.last().map(|field| field.data),
            Some([1, 2, 3].as_slice())
        );

        let (fields, malformed) = parse_extra(&[]);
        assert!(fields.is_empty());
        assert_eq!(malformed, None);
    }

    #[test]
    fn parse_extra_stops_at_a_truncated_field() {
        // Four byte header, three of data; then a header claiming nine bytes
        // with two present.
        let mut extra = Vec::new();
        extra.extend_from_slice(&EXT_TIMESTAMP.to_le_bytes());
        extra.extend_from_slice(&3u16.to_le_bytes());
        extra.extend_from_slice(&[1, 2, 3]);
        extra.extend_from_slice(&UNIX_IDS.to_le_bytes());
        extra.extend_from_slice(&9u16.to_le_bytes());
        extra.extend_from_slice(&[4, 5]);

        let (fields, malformed) = parse_extra(&extra);
        assert_eq!(fields.len(), 1);
        assert_eq!(fields.first().map(|field| field.id), Some(EXT_TIMESTAMP));
        assert_eq!(malformed, Some(7));

        // A tail too short to hold a field header is malformed at its start.
        let (fields, malformed) = parse_extra(extra.get(..9).expect("nine bytes"));
        assert_eq!(fields.len(), 1);
        assert_eq!(malformed, Some(7));
    }
}
