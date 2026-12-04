//! The Inno setup the installer carries (D170). `scripts/package.ps1` appends it to this program
//! with a trailer: `MAGIC`, the setup's length and the installed size, each a little-endian u64.
//! Signing then appends the Authenticode signature after the trailer (and may pad to 8 bytes),
//! so the trailer is looked for just before the signature the PE header points at.

use std::io::{self, Read, Seek, SeekFrom};

pub const MAGIC: &[u8; 8] = b"RNGDINST";
const TRAILER: u64 = 24;

/// Where the setup is in the file, and how many bytes the installed version takes.
#[derive(Debug, PartialEq, Eq)]
pub struct Payload {
    pub offset: u64,
    pub len: u64,
    pub installed: u64,
}

pub fn find(file: &mut (impl Read + Seek)) -> io::Result<Option<Payload>> {
    let size = file.seek(SeekFrom::End(0))?;
    let end = match signature_offset(file)? {
        Some(offset) if offset <= size => offset,
        _ => size,
    };
    // Up to 7 bytes of padding between the trailer and the signature.
    for pad in 0..8 {
        let Some(start) = end.checked_sub(TRAILER + pad) else {
            break;
        };
        let mut trailer = [0u8; TRAILER as usize];
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut trailer)?;
        if &trailer[..8] != MAGIC {
            continue;
        }
        let len = u64::from_le_bytes(trailer[8..16].try_into().unwrap_or_default());
        let installed = u64::from_le_bytes(trailer[16..24].try_into().unwrap_or_default());
        return Ok(start.checked_sub(len).map(|offset| Payload {
            offset,
            len,
            installed,
        }));
    }
    Ok(None)
}

/// The file offset of the Authenticode signature: the PE optional header's security directory
/// (data directory 4), whose address is a file offset. None for an unsigned file.
fn signature_offset(file: &mut (impl Read + Seek)) -> io::Result<Option<u64>> {
    let mut head = vec![0u8; 1024];
    file.seek(SeekFrom::Start(0))?;
    let n = file.read(&mut head)?;
    head.truncate(n);
    let u16_at = |i: usize| head.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_at = |i: usize| {
        head.get(i..i + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let Some(pe) = u32_at(0x3c).map(|v| v as usize) else {
        return Ok(None);
    };
    if head.get(pe..pe + 4) != Some(b"PE\0\0") {
        return Ok(None);
    }
    let optional = pe + 24;
    // Data directories start 96 bytes into a PE32 optional header, 112 into a PE32+ one.
    let dirs = match u16_at(optional) {
        Some(0x10b) => optional + 96,
        Some(0x20b) => optional + 112,
        _ => return Ok(None),
    };
    match (u32_at(dirs + 4 * 8), u32_at(dirs + 4 * 8 + 4)) {
        (Some(offset), Some(size)) if offset != 0 && size != 0 => Ok(Some(offset.into())),
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// A PE32+ header with its security directory at `signature`, if any.
    fn pe(signature: Option<u32>) -> Vec<u8> {
        let mut f = vec![0u8; 512];
        f[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        f[0x80..0x84].copy_from_slice(b"PE\0\0");
        let optional = 0x80 + 24;
        f[optional..optional + 2].copy_from_slice(&0x20bu16.to_le_bytes());
        if let Some(offset) = signature {
            let dir = optional + 112 + 32;
            f[dir..dir + 4].copy_from_slice(&offset.to_le_bytes());
            f[dir + 4..dir + 8].copy_from_slice(&64u32.to_le_bytes());
        }
        f
    }

    fn append(f: &mut Vec<u8>, setup: &[u8], installed: u64) {
        f.extend_from_slice(setup);
        f.extend_from_slice(MAGIC);
        f.extend_from_slice(&(setup.len() as u64).to_le_bytes());
        f.extend_from_slice(&installed.to_le_bytes());
    }

    #[test]
    fn unsigned() {
        let mut f = pe(None);
        append(&mut f, b"setup bytes", 1234);
        let p = find(&mut Cursor::new(f)).unwrap().unwrap();
        assert_eq!(
            p,
            Payload {
                offset: 512,
                len: 11,
                installed: 1234
            }
        );
    }

    #[test]
    fn signed_with_padding() {
        let mut f = pe(None);
        append(&mut f, b"setup", 99);
        f.extend_from_slice(&[0; 5]); // the signer's padding to 8 bytes
        let signature = f.len() as u32;
        f.extend_from_slice(&[0xAA; 64]);
        f[..512].copy_from_slice(&pe(Some(signature)));
        let p = find(&mut Cursor::new(f)).unwrap().unwrap();
        assert_eq!(
            p,
            Payload {
                offset: 512,
                len: 5,
                installed: 99
            }
        );
    }

    #[test]
    fn none_without_trailer() {
        let f = pe(None);
        assert_eq!(find(&mut Cursor::new(f)).unwrap(), None);
        assert_eq!(find(&mut Cursor::new(Vec::new())).unwrap(), None);
    }
}
