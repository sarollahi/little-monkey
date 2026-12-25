//! Reads ZIP files that come from elsewhere: Office documents and MCP bundles.
//!
//! Names, sizes and compression ratios are checked for the whole file before
//! anything is unpacked, and every member is checked against its checksum. The
//! caller sets the limits. Encrypted, multi-part and ZIP64 files are refused.

use std::collections::BTreeMap;
use std::io::{Cursor, Read};

use flate2::read::DeflateDecoder;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ZipError {
    Invalid(String),
    Unsafe(String),
    TooLarge(String),
}

impl std::fmt::Display for ZipError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::Invalid(message) | Self::Unsafe(message) | Self::TooLarge(message)) = self;
        formatter.write_str(message)
    }
}

type ZipResult<T> = Result<T, ZipError>;

pub(crate) struct ZipLimits {
    pub entries: usize,
    pub member_bytes: u64,
    pub total_bytes: u64,
    pub compression_ratio: u64,
}

#[derive(Debug, Clone)]
struct ZipMember {
    flags: u16,
    method: u16,
    crc32: u32,
    compressed_size: u32,
    uncompressed_size: u32,
    local_offset: u32,
    unix_mode: u32,
}

#[derive(Debug)]
pub(crate) struct SafeZip<'a> {
    bytes: &'a [u8],
    members: BTreeMap<String, ZipMember>,
}

impl<'a> SafeZip<'a> {
    pub fn open(bytes: &'a [u8], limits: &ZipLimits) -> ZipResult<Self> {
        let minimum = 22;
        if bytes.len() < minimum {
            return Err(invalid("not a valid ZIP archive"));
        }
        let search_start = bytes.len().saturating_sub(65_557);
        let eocd = (search_start..=bytes.len() - minimum)
            .rev()
            .find(|offset| bytes.get(*offset..*offset + 4) == Some(&[0x50, 0x4b, 0x05, 0x06]))
            .ok_or_else(|| invalid("ZIP directory is missing"))?;
        let disk = u16_at(bytes, eocd + 4)?;
        let directory_disk = u16_at(bytes, eocd + 6)?;
        let disk_entries = u16_at(bytes, eocd + 8)? as usize;
        let entries = u16_at(bytes, eocd + 10)? as usize;
        let directory_size = u32_at(bytes, eocd + 12)? as usize;
        let directory_offset = u32_at(bytes, eocd + 16)? as usize;
        let comment_len = u16_at(bytes, eocd + 20)? as usize;
        if disk != 0
            || directory_disk != 0
            || disk_entries != entries
            || entries > limits.entries
            || eocd + minimum + comment_len > bytes.len()
            || directory_offset
                .checked_add(directory_size)
                .is_none_or(|end| end > eocd)
        {
            return Err(ZipError::Unsafe(
                "multi-disk, ZIP64, oversized, or malformed ZIP is rejected".to_string(),
            ));
        }
        let mut cursor = directory_offset;
        let mut members = BTreeMap::new();
        let mut total_uncompressed = 0_u64;
        for _ in 0..entries {
            if bytes.get(cursor..cursor + 4) != Some(&[0x50, 0x4b, 0x01, 0x02]) {
                return Err(invalid("malformed ZIP central directory"));
            }
            let flags = u16_at(bytes, cursor + 8)?;
            let method = u16_at(bytes, cursor + 10)?;
            let crc32 = u32_at(bytes, cursor + 16)?;
            let compressed_size = u32_at(bytes, cursor + 20)?;
            let uncompressed_size = u32_at(bytes, cursor + 24)?;
            let name_len = u16_at(bytes, cursor + 28)? as usize;
            let extra_len = u16_at(bytes, cursor + 30)? as usize;
            let comment_len = u16_at(bytes, cursor + 32)? as usize;
            let unix_mode = u32_at(bytes, cursor + 38)? >> 16;
            let local_offset = u32_at(bytes, cursor + 42)?;
            let header_end = cursor.checked_add(46).ok_or_else(overflow)?;
            let name_end = header_end.checked_add(name_len).ok_or_else(overflow)?;
            let entry_end = name_end
                .checked_add(extra_len)
                .and_then(|value| value.checked_add(comment_len))
                .ok_or_else(overflow)?;
            if entry_end > bytes.len() || entry_end > directory_offset + directory_size {
                return Err(invalid("ZIP central entry is truncated"));
            }
            if flags & 0x0001 != 0 || !matches!(method, 0 | 8) {
                return Err(ZipError::Unsafe(
                    "encrypted or unsupported ZIP members are rejected".to_string(),
                ));
            }
            let name = std::str::from_utf8(&bytes[header_end..name_end])
                .map_err(|_| invalid("ZIP member name is not UTF-8"))?;
            cursor = entry_end;
            // Some programs list folders too. They hold nothing, and the names
            // of the files say which folders there are.
            if let (Some(folder), 0) = (name.strip_suffix('/'), uncompressed_size) {
                validate_member_name(folder)?;
                continue;
            }
            validate_member_name(name)?;
            if u64::from(uncompressed_size) > limits.member_bytes
                || (compressed_size == 0 && uncompressed_size != 0)
                || (compressed_size != 0
                    && u64::from(uncompressed_size)
                        > u64::from(compressed_size).saturating_mul(limits.compression_ratio))
            {
                return Err(ZipError::TooLarge(
                    "ZIP member exceeds size or compression-ratio limits".to_string(),
                ));
            }
            total_uncompressed = total_uncompressed
                .checked_add(u64::from(uncompressed_size))
                .ok_or_else(overflow)?;
            if total_uncompressed > limits.total_bytes {
                return Err(ZipError::TooLarge(
                    "ZIP expanded size exceeds the configured limit".to_string(),
                ));
            }
            let member = ZipMember {
                flags,
                method,
                crc32,
                compressed_size,
                uncompressed_size,
                local_offset,
                unix_mode,
            };
            if members.insert(name.to_string(), member).is_some() {
                return Err(ZipError::Unsafe(
                    "duplicate ZIP member names are rejected".to_string(),
                ));
            }
        }
        if cursor != directory_offset + directory_size {
            return Err(invalid("ZIP directory length is inconsistent"));
        }
        Ok(Self { bytes, members })
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.members.keys().map(String::as_str)
    }

    /// The Unix file type and permissions, or zero when the program that made
    /// the file did not record any.
    pub fn unix_mode(&self, name: &str) -> u32 {
        self.members.get(name).map_or(0, |member| member.unix_mode)
    }

    pub fn read(&self, name: &str) -> ZipResult<Option<Vec<u8>>> {
        let Some(member) = self.members.get(name) else {
            return Ok(None);
        };
        let offset = member.local_offset as usize;
        if self.bytes.get(offset..offset + 4) != Some(&[0x50, 0x4b, 0x03, 0x04]) {
            return Err(ZipError::Invalid(format!(
                "ZIP local header is missing for {name}"
            )));
        }
        let local_flags = u16_at(self.bytes, offset + 6)?;
        let local_method = u16_at(self.bytes, offset + 8)?;
        let name_len = u16_at(self.bytes, offset + 26)? as usize;
        let extra_len = u16_at(self.bytes, offset + 28)? as usize;
        if local_flags != member.flags || local_method != member.method {
            return Err(ZipError::Unsafe(
                "ZIP central/local metadata mismatch".to_string(),
            ));
        }
        let data_start = offset
            .checked_add(30)
            .and_then(|value| value.checked_add(name_len))
            .and_then(|value| value.checked_add(extra_len))
            .ok_or_else(overflow)?;
        let data_end = data_start
            .checked_add(member.compressed_size as usize)
            .ok_or_else(overflow)?;
        let compressed = self
            .bytes
            .get(data_start..data_end)
            .ok_or_else(|| invalid("ZIP member is truncated"))?;
        let mut output = Vec::with_capacity(member.uncompressed_size as usize);
        if member.method == 0 {
            output.extend_from_slice(compressed);
        } else {
            DeflateDecoder::new(Cursor::new(compressed))
                .take(u64::from(member.uncompressed_size) + 1)
                .read_to_end(&mut output)
                .map_err(|error| ZipError::Invalid(format!("{name}: {error}")))?;
        }
        if output.len() != member.uncompressed_size as usize
            || crc32fast::hash(&output) != member.crc32
        {
            return Err(ZipError::Invalid(format!(
                "ZIP member integrity check failed: {name}"
            )));
        }
        Ok(Some(output))
    }

    pub fn require(&self, name: &str) -> ZipResult<Vec<u8>> {
        self.read(name)?
            .ok_or_else(|| ZipError::Invalid(format!("required member is missing: {name}")))
    }
}

fn invalid(message: &str) -> ZipError {
    ZipError::Invalid(message.to_string())
}

fn overflow() -> ZipError {
    invalid("ZIP offset overflow")
}

fn u16_at(bytes: &[u8], offset: usize) -> ZipResult<u16> {
    let value = bytes
        .get(offset..offset + 2)
        .ok_or_else(|| invalid("truncated ZIP integer"))?;
    Ok(u16::from_le_bytes([value[0], value[1]]))
}

fn u32_at(bytes: &[u8], offset: usize) -> ZipResult<u32> {
    let value = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| invalid("truncated ZIP integer"))?;
    Ok(u32::from_le_bytes([value[0], value[1], value[2], value[3]]))
}

fn validate_member_name(name: &str) -> ZipResult<()> {
    if name.is_empty()
        || name.len() > 1_024
        || name.starts_with('/')
        || name.contains('\\')
        || name.contains('\0')
        || name.split('/').any(|part| matches!(part, "" | "." | ".."))
        || name.as_bytes().get(1) == Some(&b':')
    {
        return Err(ZipError::Unsafe("unsafe ZIP member path".to_string()));
    }
    Ok(())
}

/// Writes uncompressed ZIP files for tests: name, content and Unix mode.
#[cfg(test)]
pub(crate) fn stored_zip(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut central = Vec::new();
    for (name, body, mode) in entries {
        let offset = bytes.len() as u32;
        let mut shared = Vec::new();
        shared.extend_from_slice(&[0; 8]); // flags, method, time, date
        shared.extend_from_slice(&crc32fast::hash(body).to_le_bytes());
        shared.extend_from_slice(&(body.len() as u32).to_le_bytes());
        shared.extend_from_slice(&(body.len() as u32).to_le_bytes());
        shared.extend_from_slice(&(name.len() as u16).to_le_bytes());
        shared.extend_from_slice(&0_u16.to_le_bytes());

        bytes.extend_from_slice(&0x04034b50_u32.to_le_bytes());
        bytes.extend_from_slice(&20_u16.to_le_bytes());
        bytes.extend_from_slice(&shared);
        bytes.extend_from_slice(name.as_bytes());
        bytes.extend_from_slice(body);

        central.extend_from_slice(&0x02014b50_u32.to_le_bytes());
        central.extend_from_slice(&20_u16.to_le_bytes());
        central.extend_from_slice(&20_u16.to_le_bytes());
        central.extend_from_slice(&shared);
        central.extend_from_slice(&[0; 6]); // comment, disk, internal attributes
        central.extend_from_slice(&(mode << 16).to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let directory_offset = bytes.len() as u32;
    bytes.extend_from_slice(&central);
    bytes.extend_from_slice(&0x06054b50_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]); // disks
    bytes.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    bytes.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    bytes.extend_from_slice(&(central.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&directory_offset.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: ZipLimits = ZipLimits {
        entries: 3,
        member_bytes: 10,
        total_bytes: 15,
        compression_ratio: 250,
    };

    #[test]
    fn reads_members_and_skips_folders() {
        let bytes = stored_zip(&[("a/", b"", 0o40755), ("a/run", b"hello", 0o100755)]);
        let zip = SafeZip::open(&bytes, &LIMITS).unwrap();
        assert_eq!(zip.names().collect::<Vec<_>>(), ["a/run"]);
        assert_eq!(zip.require("a/run").unwrap(), b"hello");
        assert_eq!(zip.unix_mode("a/run") & 0o777, 0o755);
        assert!(zip.read("missing").unwrap().is_none());
    }

    #[test]
    fn names_that_leave_the_folder_are_refused() {
        for name in [
            "../a",
            "a/../../b",
            "/etc/a",
            "a\\b",
            "C:/a",
            "a//b",
            "./a",
            "../",
            "a/../",
        ] {
            let bytes = stored_zip(&[(name, b"", 0)]);
            assert!(
                matches!(SafeZip::open(&bytes, &LIMITS), Err(ZipError::Unsafe(_))),
                "{name}"
            );
        }
    }

    #[test]
    fn limits_and_damage_are_noticed() {
        let open = |entries: &[(&str, &[u8], u32)]| {
            SafeZip::open(&stored_zip(entries), &LIMITS).map(|_| ())
        };
        let nine = [7_u8; 9];
        assert!(open(&[("a", &nine, 0)]).is_ok());
        assert!(matches!(
            open(&[("a", &[7; 11], 0)]),
            Err(ZipError::TooLarge(_))
        ));
        assert!(matches!(
            open(&[("a", &nine, 0), ("b", &nine, 0)]),
            Err(ZipError::TooLarge(_))
        ));
        assert!(matches!(
            open(&[("a", b"", 0), ("a", b"", 0)]),
            Err(ZipError::Unsafe(_))
        ));
        assert!(open(&[("a", b"", 0), ("b", b"", 0), ("c", b"", 0), ("d", b"", 0)]).is_err());

        let mut damaged = stored_zip(&[("a", b"hello", 0)]);
        let at = damaged
            .windows(5)
            .position(|part| part == b"hello")
            .unwrap();
        damaged[at] = b'j';
        let zip = SafeZip::open(&damaged, &LIMITS).unwrap();
        assert!(matches!(zip.read("a"), Err(ZipError::Invalid(_))));
    }
}
