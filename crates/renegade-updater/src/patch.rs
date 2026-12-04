//! `zstd-ref` (docs/specs/updater.md, "Patch format"): the new file zstd-compressed with the old
//! one as a reference prefix, as `zstd --patch-from` does, with long-distance matching and a
//! window that covers both files. A full file is the same without the prefix. Both are
//! decompressed as a stream, each byte counted and hashed on its way out, so a file that is not
//! the one signed is never mistaken for it and a patch cannot grow past the size signed.

use crate::{Error, invalid, named};
use ring::digest;
use std::io::{self, BufReader, Read, Write};

/// The compression level of patches and full files: zstd's highest short of `--ultra`. Slow to
/// make (the release tool's job), as fast as any level to apply.
const LEVEL: i32 = 19;
/// The largest window zstd has on 64-bit machines: 2 GiB.
const WINDOW_LOG_MAX: u32 = 31;

/// Writes to `out` the `zstd-ref` patch that makes `new` (`new_size` bytes) from `old`.
pub fn create(old: &[u8], mut new: impl Read, new_size: u64, out: impl Write) -> io::Result<()> {
    let mut encoder = zstd::stream::write::Encoder::with_ref_prefix(out, LEVEL, old)?;
    encoder.long_distance_matching(true)?;
    encoder.window_log(window_log(old.len() as u64 + new_size))?;
    encoder.set_pledged_src_size(Some(new_size))?;
    io::copy(&mut new, &mut encoder)?;
    encoder.finish()?.flush()
}

/// Writes to `out` the full file: `new` (`size` bytes), compressed as a patch is, from nothing.
pub fn compress(new: impl Read, size: u64, out: impl Write) -> io::Result<()> {
    create(&[], new, size, out)
}

/// Writes to `out` the file `patch` makes from `old`, if it is `size` bytes long and its hash is
/// `hash`. `out` may hold a part of the file when this fails: the caller throws it away.
pub fn apply(
    old: &[u8],
    patch: impl Read,
    out: impl Write,
    size: u64,
    hash: &str,
) -> Result<(), Error> {
    let mut decoder = zstd::stream::read::Decoder::with_ref_prefix(BufReader::new(patch), old)?;
    decoder.window_log_max(WINDOW_LOG_MAX)?;
    checked(decoder, out, size, hash)
}

/// [`apply`] for a full file, `full` zstd-compressed.
pub fn unpack(full: impl Read, out: impl Write, size: u64, hash: &str) -> Result<(), Error> {
    let mut decoder = zstd::stream::read::Decoder::new(full)?;
    decoder.window_log_max(WINDOW_LOG_MAX)?;
    checked(decoder, out, size, hash)
}

/// The smallest window log, 2^n bytes, that covers `bytes`, within what zstd takes.
fn window_log(bytes: u64) -> u32 {
    (u64::BITS - bytes.leading_zeros()).clamp(10, WINDOW_LOG_MAX)
}

/// Copies `from` to `out`, refusing it past `size` bytes, or if it ends shorter or with another
/// hash.
fn checked(mut from: impl Read, mut out: impl Write, size: u64, hash: &str) -> Result<(), Error> {
    let mut context = digest::Context::new(&digest::SHA256);
    let mut buffer = vec![0; 1 << 20];
    let mut written = 0u64;
    loop {
        let n = match from.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(invalid(format!("the patch or file: {e}"))),
        };
        written += n as u64;
        if written > size {
            return Err(invalid("longer than the file signed"));
        }
        context.update(&buffer[..n]);
        out.write_all(&buffer[..n])?;
    }
    out.flush()?;
    if written != size || named(context.finish()) != hash {
        return Err(invalid("not the file signed"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash;

    /// Some megabytes that look like a binary: repetitive, with a little noise.
    fn binary(seed: u32, len: usize) -> Vec<u8> {
        let mut state = seed;
        (0..len)
            .map(|i| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
                if i % 64 == 0 {
                    (state >> 16) as u8
                } else {
                    (i / 7) as u8
                }
            })
            .collect()
    }

    fn patch(old: &[u8], new: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        create(old, new, new.len() as u64, &mut out).unwrap();
        out
    }

    #[test]
    fn a_patch_makes_the_new_file_from_the_old_and_is_small() {
        let old = binary(1, 4 << 20);
        let mut new = old.clone();
        new[1000..1100].copy_from_slice(&binary(2, 100));
        new.extend_from_slice(b"a release later");
        let patch = patch(&old, &new);
        assert!(patch.len() < 1000, "{} bytes", patch.len());
        let mut out = Vec::new();
        apply(&old, &patch[..], &mut out, new.len() as u64, &hash(&new)).unwrap();
        assert_eq!(out, new);
    }

    #[test]
    fn a_wrong_old_file_a_corrupted_patch_or_another_file_is_refused() {
        let old = binary(1, 1 << 20);
        let mut new = old.clone();
        new[500] ^= 1;
        let (size, signed) = (new.len() as u64, hash(&new));
        let patch = patch(&old, &new);
        let refused = |old: &[u8], patch: &[u8], size: u64, hash: &str| {
            apply(old, patch, io::sink(), size, hash).is_err()
        };
        assert!(refused(&binary(3, 1 << 20), &patch, size, &signed));
        let mut corrupted = patch.clone();
        let middle = corrupted.len() / 2;
        corrupted[middle] ^= 0xff;
        assert!(refused(&old, &corrupted, size, &signed));
        assert!(refused(&old, &patch[..patch.len() - 1], size, &signed));
        assert!(refused(&old, &patch, size, &hash(&old)));
        // Longer than signed: stopped at the size, not decompressed to the end.
        assert!(refused(&old, &patch, size - 1, &signed));
        assert!(!refused(&old, &patch, size, &signed));
    }

    #[test]
    fn a_full_file_is_unpacked_and_checked() {
        let file = binary(4, 300_000);
        let mut full = Vec::new();
        compress(&file[..], file.len() as u64, &mut full).unwrap();
        let mut out = Vec::new();
        unpack(&full[..], &mut out, file.len() as u64, &hash(&file)).unwrap();
        assert_eq!(out, file);
        assert!(unpack(&full[..], io::sink(), file.len() as u64, &hash(b"other")).is_err());
        assert!(unpack(&b"not zstd"[..], io::sink(), 8, &hash(b"not zstd")).is_err());
    }

    #[test]
    fn the_window_covers_both_files() {
        assert_eq!(window_log(0), 10);
        assert_eq!(window_log(1 << 20), 21);
        assert_eq!(window_log((1 << 20) - 1), 20);
        assert_eq!(window_log(u64::MAX), 31);
    }
}
