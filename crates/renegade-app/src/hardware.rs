//! The hardware probe on Windows (docs/specs/ai.md, D77): memory, the processor, each display
//! adapter's dedicated memory and the free disk space, read locally. `renegade_ai::Hardware`
//! turns them into a tier. Also, from the same registry, whether Renegade is the default
//! browser (D166).

use std::path::Path;

use renegade_ai::{Gpu, Hardware};
use windows_sys::Win32::{
    Foundation::ERROR_SUCCESS,
    Storage::FileSystem::GetDiskFreeSpaceExW,
    System::{
        Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_ANY, RegGetValueW},
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
    },
};

/// The display adapters' device class: one numbered subkey per adapter driver.
const DISPLAY_CLASS: &str =
    r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
// ponytail: the first 32 subkeys, which is more adapters than a computer has; the class also
// keeps entries of adapters removed since, which can count an old GPU. Ask DXGI for the
// adapters present when that misleads a pick.
const ADAPTERS: u32 = 32;
const MB: u64 = 1 << 20;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// A value under `root`, as its bytes.
fn registry(root: HKEY, key: &str, value: &str) -> Option<Vec<u8>> {
    let (key, value) = (wide(key), wide(value));
    let mut size = 0u32;
    // SAFETY: NUL-terminated strings that outlive the call; a null buffer asks for the size.
    let status = unsafe {
        RegGetValueW(
            root,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_ANY,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    // SAFETY: `data` is `size` bytes, as Windows asked for; it writes at most that.
    let status = unsafe {
        RegGetValueW(
            root,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_ANY,
            std::ptr::null_mut(),
            data.as_mut_ptr().cast(),
            &mut size,
        )
    };
    (status == ERROR_SUCCESS).then(|| {
        data.truncate(size as usize);
        data
    })
}

/// Whether the installer registered Renegade with Windows for this user, and whether Windows
/// opens `http` links with it (the user's choice of the `RenegadeURL` ProgID; Windows 11 keeps
/// it in `UserChoiceLatest` too).
pub(crate) fn default_browser() -> (bool, bool) {
    let (key, value) = (wide(r"Software\RegisteredApplications"), wide("Renegade"));
    let mut size = 0u32;
    // SAFETY: NUL-terminated strings that outlive the call; a null buffer asks for the size.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_ANY,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        )
    };
    let registered = status == ERROR_SUCCESS;
    if !registered {
        // ponytail: the owner's installed copy said "not installed" where a fresh start of the
        // same build did not; this says why. Drop it once that is understood.
        log::info!(
            "default browser: Windows registration not read (error {status}), running {:?}",
            std::env::current_exe().ok()
        );
    }
    let choice = r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\http";
    let default = ["UserChoiceLatest", "UserChoice"].iter().any(|key| {
        registry(HKEY_CURRENT_USER, &format!(r"{choice}\{key}"), "ProgId")
            .is_some_and(|id| text(&id) == "RenegadeURL")
    });
    (registered, default)
}

fn text(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    String::from_utf16_lossy(&units)
        .trim_end_matches('\0')
        .to_owned()
}

/// A number stored as a QWORD, a DWORD, or four or eight bytes of binary.
fn number(bytes: &[u8]) -> Option<u64> {
    match bytes.len() {
        8 => Some(u64::from_le_bytes(bytes.try_into().ok()?)),
        4 => Some(u64::from(u32::from_le_bytes(bytes.try_into().ok()?))),
        _ => None,
    }
}

fn gpus() -> Vec<Gpu> {
    (0..ADAPTERS)
        .filter_map(|n| {
            let key = format!(r"{DISPLAY_CLASS}\{n:04}");
            let name = text(&registry(HKEY_LOCAL_MACHINE, &key, "DriverDesc")?);
            let memory = registry(HKEY_LOCAL_MACHINE, &key, "HardwareInformation.qwMemorySize")
                .or_else(|| registry(HKEY_LOCAL_MACHINE, &key, "HardwareInformation.MemorySize"))
                .and_then(|b| number(&b))
                .unwrap_or(0);
            Some(Gpu {
                name,
                memory_mb: memory / MB,
            })
        })
        .collect()
}

/// Reads this computer. `models` is the folder models would be downloaded to (or one on the
/// same drive).
pub fn probe(models: &Path) -> Hardware {
    let mut memory = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `memory` is a MEMORYSTATUSEX with its length set, as the call requires.
    let read = unsafe { GlobalMemoryStatusEx(&mut memory) } != 0;
    let (ram_mb, free_ram_mb) = match read {
        true => (memory.ullTotalPhys / MB, memory.ullAvailPhys / MB),
        false => (0, 0),
    };
    let mut free = 0u64;
    let folder = wide(&models.to_string_lossy());
    // SAFETY: a NUL-terminated path that outlives the call; the totals it may skip are null.
    let disk = unsafe {
        GetDiskFreeSpaceExW(
            folder.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } != 0;
    let cpu = registry(
        HKEY_LOCAL_MACHINE,
        r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
        "ProcessorNameString",
    )
    .map(|b| text(&b).trim().to_owned())
    .unwrap_or_default();
    Hardware {
        ram_mb,
        free_ram_mb,
        cpu,
        cores: std::thread::available_parallelism().map_or(1, |n| n.get()),
        gpus: gpus(),
        free_disk_mb: if disk { free / MB } else { 0 },
    }
}

/// The user's own language in Windows' regional settings (`en-US`), for the page translator's
/// default (D177); empty if it cannot be read.
pub(crate) fn locale() -> String {
    registry(
        HKEY_CURRENT_USER,
        r"Control Panel\International",
        "LocaleName",
    )
    .map(|bytes| text(&bytes))
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_numbers_in_their_three_forms() {
        assert_eq!(number(&(8u64 << 30).to_le_bytes()), Some(8 << 30));
        assert_eq!(number(&(512u32 << 20).to_le_bytes()), Some(512 << 20));
        assert_eq!(number(&[1, 2]), None);
        assert_eq!(text(&[b'G', 0, b'P', 0, b'U', 0, 0, 0]), "GPU");
    }

    /// Reads this machine: whatever it has, the probe finds memory and a tier.
    #[test]
    fn this_computer_has_a_tier() {
        let hardware = probe(&std::env::temp_dir());
        assert!(hardware.ram_mb > 0 && hardware.free_ram_mb <= hardware.ram_mb);
        assert!(hardware.cores > 0 && hardware.free_disk_mb > 0);
        assert!(hardware.tier() <= 4);
    }
}
