//! The signer pin (docs/specs/updater.md, "Code signing", D130): the installer, the one program
//! the updater would download and run as it is, must carry an Authenticode signature made with
//! the key of the certificate compiled into the app, a second line behind the release manifest's
//! signature: a stolen update key alone cannot make Renegade run a program. A self-signed
//! certificate does not chain to anything Windows trusts, so Windows' own check
//! (`WinVerifyTrust`, FFI besides) cannot say this; it is checked here, with `ring`:
//!
//! 1. the PE file's Authenticode digest (SHA-256 of the file without its checksum, its
//!    certificate table entry and the table itself) is the one the signature names;
//! 2. the signed attributes' message digest is the SHA-256 of that statement;
//! 3. the signed attributes carry an RSA PKCS #1 SHA-256 signature by the pinned certificate's
//!    key.
//!
//! The certificates inside the file, their dates and any timestamp are not looked at: the pin
//! is the key. Only DER (as signtool and PowerShell's `Set-AuthenticodeSignature` write), only
//! the first signature, only SHA-256.

use crate::{Error, invalid};
use ring::{digest, signature};

const OID_SIGNED_DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x02];
const OID_SHA256: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01];
const OID_MESSAGE_DIGEST: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x04];

/// Whether `pe`, a Windows executable or DLL, is signed with the key of `certificate` (DER).
pub fn verify(pe: &[u8], certificate: &[u8]) -> Result<(), Error> {
    let key = rsa_key(certificate)?;
    let (digest, signed) = signature_of(pe)?;
    if digest != authenticode_digest(pe)?.as_ref() {
        return Err(invalid("the program is not the one signed"));
    }
    let message = message_digest(signed.attributes)?;
    if message != digest::digest(&digest::SHA256, signed.statement).as_ref() {
        return Err(invalid("the signature is not over the program's digest"));
    }
    // The signature is over the attributes as a SET, not as the [0] they are stored as.
    let mut attributes = signed.attributes.to_vec();
    attributes[0] = 0x31;
    signature::UnparsedPublicKey::new(&signature::RSA_PKCS1_2048_8192_SHA256, key)
        .verify(&attributes, signed.signature)
        .map_err(|_| invalid("not signed by Renegade's certificate"))
}

fn bad(what: &str) -> Error {
    invalid(format!("Authenticode: {what}"))
}

/// One DER element: its tag, its contents, and the whole of it.
struct Element<'a> {
    tag: u8,
    contents: &'a [u8],
    whole: &'a [u8],
}

/// The DER elements one after another in `bytes`.
struct Der<'a>(&'a [u8]);

impl<'a> Der<'a> {
    fn next(&mut self) -> Result<Element<'a>, Error> {
        let bytes = self.0;
        let (&tag, rest) = bytes.split_first().ok_or_else(|| bad("short"))?;
        let (&first, rest) = rest.split_first().ok_or_else(|| bad("short"))?;
        let (length, rest) = match first {
            0..=0x7f => (first as usize, rest),
            0x81..=0x84 => {
                let n = (first & 0x7f) as usize;
                let (length, rest) = rest.split_at_checked(n).ok_or_else(|| bad("short"))?;
                (length.iter().fold(0, |a, &b| (a << 8) | b as usize), rest)
            }
            _ => return Err(bad("not DER")),
        };
        let contents = rest.get(..length).ok_or_else(|| bad("short"))?;
        let used = bytes.len() - rest.len() + length;
        self.0 = &bytes[used..];
        Ok(Element {
            tag,
            contents,
            whole: &bytes[..used],
        })
    }

    /// The next element, which must have `tag`.
    fn expect(&mut self, tag: u8) -> Result<Element<'a>, Error> {
        let element = self.next()?;
        if element.tag != tag {
            return Err(bad("not the structure expected"));
        }
        Ok(element)
    }
}

/// The RSA public key (`RSAPublicKey`, DER) of an X.509 certificate.
fn rsa_key(certificate: &[u8]) -> Result<&[u8], Error> {
    let certificate = Der(certificate).expect(0x30)?;
    let mut tbs = Der(Der(certificate.contents).expect(0x30)?.contents);
    let mut fields = Vec::new();
    while !tbs.0.is_empty() {
        let field = tbs.next()?;
        // The optional version, [0].
        if !(fields.is_empty() && field.tag == 0xa0) {
            fields.push(field);
        }
    }
    // serial, signature algorithm, issuer, validity, subject, public key info.
    let info = fields
        .get(5)
        .ok_or_else(|| bad("a certificate without a key"))?;
    let mut info = Der(info.contents);
    info.expect(0x30)?;
    let bits = info.expect(0x03)?;
    match bits.contents.split_first() {
        Some((0, key)) => Ok(key),
        _ => Err(bad("the certificate's key")),
    }
}

struct Signed<'a> {
    /// The signed statement's contents, `SpcIndirectDataContent` without its tag and length.
    statement: &'a [u8],
    /// The signed attributes, whole, as stored (`[0]`).
    attributes: &'a [u8],
    signature: &'a [u8],
}

/// The PE file's first Authenticode signature: the digest it names, and what is signed.
fn signature_of(pe: &[u8]) -> Result<(&[u8], Signed<'_>), Error> {
    let Layout { offset, size, .. } = layout(pe)?;
    let table = pe
        .get(offset..offset + size)
        .filter(|t| t.len() >= 8)
        .ok_or_else(|| bad("the program is not signed"))?;
    let length = u32::from_le_bytes([table[0], table[1], table[2], table[3]]) as usize;
    // WIN_CERT_TYPE_PKCS_SIGNED_DATA
    if u16::from_le_bytes([table[6], table[7]]) != 2 {
        return Err(bad("not a PKCS #7 signature"));
    }
    let blob = table
        .get(8..length)
        .ok_or_else(|| bad("the signature's length"))?;
    let content_info = Der(blob).expect(0x30)?;
    let mut content_info = Der(content_info.contents);
    if content_info.expect(0x06)?.contents != OID_SIGNED_DATA {
        return Err(bad("not signed data"));
    }
    let signed_data = Der(content_info.expect(0xa0)?.contents).expect(0x30)?;
    let mut fields = Der(signed_data.contents);
    fields.expect(0x02)?;
    fields.expect(0x31)?;
    let content = fields.expect(0x30)?;
    let mut signer_infos = None;
    while !fields.0.is_empty() {
        let field = fields.next()?;
        if field.tag == 0x31 {
            signer_infos = Some(field);
        }
    }
    let signer_infos = signer_infos.ok_or_else(|| bad("no signer"))?;

    // encapContentInfo: the SpcIndirectDataContent, whose DigestInfo names the file's digest.
    let mut content = Der(content.contents);
    content.expect(0x06)?;
    let statement = Der(content.expect(0xa0)?.contents).expect(0x30)?;
    let mut parts = Der(statement.contents);
    parts.expect(0x30)?;
    let mut digest_info = Der(parts.expect(0x30)?.contents);
    sha256(digest_info.expect(0x30)?.contents)?;
    let named = digest_info.expect(0x04)?.contents;

    let mut signer = Der(Der(signer_infos.contents).expect(0x30)?.contents);
    signer.expect(0x02)?;
    signer.next()?; // the signer's identifier: the pin is the key
    sha256(signer.expect(0x30)?.contents)?;
    let attributes = signer.expect(0xa0)?.whole;
    signer.expect(0x30)?; // rsaEncryption or sha256WithRSAEncryption: ring checks the key
    let signature = signer.expect(0x04)?.contents;
    Ok((
        named,
        Signed {
            statement: statement.contents,
            attributes,
            signature,
        },
    ))
}

/// An AlgorithmIdentifier that names SHA-256.
fn sha256(algorithm: &[u8]) -> Result<(), Error> {
    match Der(algorithm).expect(0x06)?.contents == OID_SHA256 {
        true => Ok(()),
        false => Err(bad("not SHA-256")),
    }
}

/// The `messageDigest` attribute among the signed attributes.
fn message_digest(attributes: &[u8]) -> Result<&[u8], Error> {
    let mut list = Der(Der(attributes).expect(0xa0)?.contents);
    while !list.0.is_empty() {
        let mut attribute = Der(list.expect(0x30)?.contents);
        if attribute.expect(0x06)?.contents == OID_MESSAGE_DIGEST {
            return Ok(Der(attribute.expect(0x31)?.contents).expect(0x04)?.contents);
        }
    }
    Err(bad("no message digest"))
}

/// Where a PE file's checksum is, its certificate table's directory entry, and the table.
struct Layout {
    checksum: usize,
    entry: usize,
    offset: usize,
    size: usize,
}

fn layout(pe: &[u8]) -> Result<Layout, Error> {
    let u16_at = |at: usize| pe.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_at = |at: usize| {
        pe.get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    if pe.get(..2) != Some(b"MZ") {
        return Err(bad("not a program"));
    }
    let header = u32_at(0x3c).ok_or_else(|| bad("not a program"))?;
    if pe.get(header..header + 4) != Some(b"PE\0\0") {
        return Err(bad("not a program"));
    }
    let optional = header + 24;
    let directories = match u16_at(optional) {
        Some(0x10b) => optional + 96,
        Some(0x20b) => optional + 112,
        _ => return Err(bad("not a program")),
    };
    let entry = directories + 4 * 8;
    let offset = u32_at(entry).ok_or_else(|| bad("not a program"))?;
    let size = u32_at(entry + 4).ok_or_else(|| bad("not a program"))?;
    if offset == 0 || size == 0 {
        return Err(bad("the program is not signed"));
    }
    Ok(Layout {
        checksum: optional + 64,
        entry,
        offset,
        size,
    })
}

/// The file's Authenticode digest: all of it but the checksum, the certificate table's entry
/// and the table, which signtool puts at the end. Equal to the spec's section-by-section digest
/// for the files linkers write.
fn authenticode_digest(pe: &[u8]) -> Result<digest::Digest, Error> {
    let Layout {
        checksum,
        entry,
        offset,
        size,
    } = layout(pe)?;
    let end = offset
        .checked_add(size)
        .filter(|&end| end <= pe.len() && entry + 8 <= offset)
        .ok_or_else(|| bad("the certificate table"))?;
    let mut context = digest::Context::new(&digest::SHA256);
    context.update(&pe[..checksum]);
    context.update(&pe[checksum + 4..entry]);
    context.update(&pe[entry + 8..offset]);
    context.update(&pe[end..]);
    Ok(context.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIGNED: &[u8] = include_bytes!("../../../tests/fixtures/updater/signed.exe");
    const SIGNER: &[u8] = include_bytes!("../../../tests/fixtures/updater/test-signer.cer");
    const OTHER: &[u8] = include_bytes!("../../../tests/fixtures/updater/other-signer.cer");
    const RENEGADE: &[u8] = include_bytes!("../../../packaging/signing/renegade-selfsigned.cer");

    #[test]
    fn a_program_signed_with_the_pinned_key_passes_and_nothing_else_does() {
        verify(SIGNED, SIGNER).unwrap();
        // Another signer, Renegade's own included.
        assert!(verify(SIGNED, OTHER).is_err());
        assert!(verify(SIGNED, RENEGADE).is_err());
        // One byte changed: in the headers, the code, the signed digest, the signature.
        let offset = layout(SIGNED).unwrap().offset;
        let blob = &SIGNED[offset + 8..];
        let digest = blob
            .windows(32)
            .position(|w| w == authenticode_digest(SIGNED).unwrap().as_ref())
            .unwrap();
        for at in [
            0x80,
            0x400,
            SIGNED.len() / 2,
            offset + 8 + digest,
            SIGNED.len() - 20,
        ] {
            let mut changed = SIGNED.to_vec();
            changed[at] ^= 1;
            assert!(verify(&changed, SIGNER).is_err(), "byte {at}");
        }
        // The checksum is not covered (signtool rewrites it); the signature's entry is.
        let mut checksum = SIGNED.to_vec();
        checksum[layout(SIGNED).unwrap().checksum] ^= 1;
        verify(&checksum, SIGNER).unwrap();
        // Nor are the certificates the signature carries: the pin is the key.
        let mut carried = SIGNED.to_vec();
        carried[offset + 200] ^= 1;
        verify(&carried, SIGNER).unwrap();
        // Unsigned, not a program, cut short.
        let mut unsigned = SIGNED[..offset].to_vec();
        let entry = layout(SIGNED).unwrap().entry;
        unsigned[entry..entry + 8].fill(0);
        assert!(verify(&unsigned, SIGNER).is_err());
        assert!(verify(b"MZ not a program", SIGNER).is_err());
        assert!(verify(&SIGNED[..SIGNED.len() - 10], SIGNER).is_err());
    }

    #[test]
    fn renegade_s_certificate_has_a_key_ring_takes() {
        // RSA 4096: within RSA_PKCS1_2048_8192_SHA256.
        assert!(rsa_key(RENEGADE).unwrap().len() > 512);
        assert!(rsa_key(SIGNER).is_ok());
        assert!(rsa_key(b"\x30\x03\x02\x01\x00").is_err());
    }
}
