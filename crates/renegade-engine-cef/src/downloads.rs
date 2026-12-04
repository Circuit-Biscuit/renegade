//! Downloads: saved in the user's Downloads folder under a name of our choosing, reported to the
//! app on every change, and opened only when the user asks. Chrome marks each finished file as
//! coming from the internet (the `Zone.Identifier` stream, "mark of the web"), as it does in
//! Chrome; nothing here removes it.

use crate::{ViewId, cs, emit, with};
use cef::*;
use log::{debug, warn};
use renegade_engine::{Download, DownloadAction, DownloadState, EngineEvent};
use std::{
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
};
use windows_sys::Win32::{
    System::Com::CoTaskMemFree,
    UI::{
        Shell::{FOLDERID_Downloads, SHGetKnownFolderPath, ShellExecuteW},
        WindowsAndMessaging::SW_SHOWNORMAL,
    },
};

/// What the engine keeps about a download.
pub struct Entry {
    path: PathBuf,
    /// Cancels it while it runs.
    callback: Option<DownloadItemCallback>,
    finished: bool,
    /// It asked where to save ("Save link as…"): not shown until a place is chosen.
    asked: bool,
}

wrap_download_handler! {
    pub struct ViewDownloads {
        view: ViewId,
    }

    impl DownloadHandler {
        // CEF's C++ default; the binding's would refuse every download.
        fn can_download(
            &self,
            _browser: Option<&mut Browser>,
            _url: Option<&CefString>,
            _request_method: Option<&CefString>,
        ) -> i32 {
            1
        }

        fn on_before_download(
            &self,
            _browser: Option<&mut Browser>,
            download_item: Option<&mut DownloadItem>,
            suggested_name: Option<&CefString>,
            callback: Option<&mut BeforeDownloadCallback>,
        ) -> i32 {
            let (Some(item), Some(callback)) = (download_item, callback) else {
                return 0;
            };
            let suggested = suggested_name.map(CefString::to_string).unwrap_or_default();
            let dir = downloads_dir();
            // "Save link as" and its kind ask where to save, as they say.
            let ask = with(|s| s.save_as.take() == Some(self.view)).unwrap_or(false);
            let path = with(|s| {
                let path = unique_path(&dir, &safe_name(&suggested), |p| {
                    p.exists() || s.downloads.values().any(|e| !e.finished && e.path == p)
                });
                s.downloads.insert(
                    item.id(),
                    Entry {
                        path: path.clone(),
                        callback: None,
                        finished: false,
                        asked: ask,
                    },
                );
                path
            });
            let Some(path) = path else { return 0 };
            debug!("download {} to {}", item.id(), path.display());
            callback.cont(Some(&cs(&path.to_string_lossy())), ask as i32);
            1
        }

        fn on_download_updated(
            &self,
            _browser: Option<&mut Browser>,
            download_item: Option<&mut DownloadItem>,
            callback: Option<&mut DownloadItemCallback>,
        ) {
            let Some(item) = download_item else { return };
            let state = if item.is_complete() != 0 {
                DownloadState::Done
            } else if item.is_canceled() != 0 {
                DownloadState::Cancelled
            } else if item.is_interrupted() != 0 {
                DownloadState::Failed
            } else {
                DownloadState::InProgress
            };
            let full_path = PathBuf::from(CefString::from(&item.full_path()).to_string());
            let id = item.id();
            let name = with(|s| {
                // Before `on_before_download` there is nothing to show yet.
                let entry = s.downloads.get_mut(&id)?;
                // A save dialog still open, or closed without saving: nothing to list.
                if entry.asked && full_path.as_os_str().is_empty() {
                    if state != DownloadState::InProgress {
                        s.downloads.remove(&id);
                    }
                    return None;
                }
                if !full_path.as_os_str().is_empty() {
                    // The user may have picked another place in the save dialog.
                    entry.path = full_path;
                }
                entry.finished = state != DownloadState::InProgress;
                entry.callback = if entry.finished { None } else { callback.cloned() };
                let name = entry.path.file_name()?.to_string_lossy().into_owned();
                Some((name, entry.path.clone()))
            })
            .flatten();
            let Some((name, path)) = name else { return };
            emit(EngineEvent::Download(Download {
                id,
                view: self.view,
                url: CefString::from(&item.url()).to_string(),
                mime: CefString::from(&item.mime_type()).to_string(),
                name,
                path,
                received: u64::try_from(item.received_bytes()).unwrap_or(0),
                total: u64::try_from(item.total_bytes()).unwrap_or(0),
                speed: u64::try_from(item.current_speed()).unwrap_or(0),
                paused: item.is_paused() != 0,
                state,
            }));
        }
    }
}

pub fn act(id: u32, action: DownloadAction) {
    let callback = with(|s| s.downloads.get(&id)?.callback.clone()).flatten();
    match action {
        DownloadAction::Cancel => {
            if let Some(callback) = callback {
                callback.cancel();
            }
        }
        // Chrome keeps the partial file and asks the server for the rest on resume (a range
        // request); a server that cannot answer one starts it over.
        DownloadAction::Pause => {
            if let Some(callback) = callback {
                callback.pause();
            }
        }
        DownloadAction::Resume => {
            if let Some(callback) = callback {
                callback.resume();
            }
        }
    }
}

/// A downloaded file opened, or shown in its folder (`reveal`).
pub fn open_path(path: &Path, reveal: bool) {
    match reveal {
        true => show_in_folder(path),
        false if path.is_file() => open(path),
        false => warn!("a download is not a file (any more); not opened"),
    }
}

fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}

/// With the program Windows uses for the file. Windows warns before running a program that
/// carries the mark of the web.
fn open(path: &Path) {
    let verb = wide("open".as_ref());
    let file = wide(path.as_os_str());
    // SAFETY: two NUL-terminated UTF-16 strings that outlive the call; no window, parameters
    // or directory.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if (result as isize) <= 32 {
        // The file's name says what was downloaded: below debug it stays out of the log.
        warn!("could not open a download");
        debug!("could not open {}", path.display());
    }
}

fn show_in_folder(path: &Path) {
    let mut explorer = std::process::Command::new("explorer.exe");
    if path.is_file() {
        // A Windows file name cannot contain a quote, so this cannot break out of the quotes.
        explorer.raw_arg(format!("/select,\"{}\"", path.display()));
    } else if let Some(dir) = path.parent() {
        explorer.arg(dir);
    }
    if let Err(e) = explorer.spawn() {
        warn!("could not show a download in its folder: {e}");
        debug!("could not show {}", path.display());
    }
}

/// The user's Downloads folder, wherever they have moved it.
fn downloads_dir() -> PathBuf {
    let mut raw = std::ptr::null_mut();
    // SAFETY: `raw` receives a buffer Windows allocates; it is read up to its NUL and freed
    // with CoTaskMemFree, as the API asks, whatever the result.
    let dir = unsafe {
        let ok = SHGetKnownFolderPath(&FOLDERID_Downloads, 0, std::ptr::null_mut(), &mut raw) == 0;
        let dir = (ok && !raw.is_null()).then(|| {
            let len = (0..).take_while(|&i| *raw.add(i) != 0).count();
            PathBuf::from(String::from_utf16_lossy(std::slice::from_raw_parts(
                raw, len,
            )))
        });
        CoTaskMemFree(raw.cast());
        dir
    };
    let dir = dir.unwrap_or_else(|| {
        PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("Downloads")
    });
    if let Err(e) = std::fs::create_dir_all(&dir) {
        warn!("cannot create {}: {e}", dir.display());
    }
    dir
}

/// A file name from a web site made safe for Windows: no folders, no characters Windows
/// refuses, no device names, never empty.
fn safe_name(suggested: &str) -> String {
    let base = suggested.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let cleaned = cleaned.trim().trim_end_matches(['.', ' ']).to_owned();
    let stem = cleaned.split('.').next().unwrap_or("").to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    match cleaned.as_str() {
        "" => "download".into(),
        _ if device => format!("_{cleaned}"),
        _ => cleaned,
    }
}

/// `dir/name`, or `dir/name (1).ext`, `(2)`… if that is taken.
fn unique_path(dir: &Path, name: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let first = dir.join(name);
    if !taken(&first) {
        return first;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name, ""),
    };
    (1..)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|p| !taken(p))
        .unwrap_or(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_web_sites_are_made_safe() {
        assert_eq!(safe_name("report.pdf"), "report.pdf");
        assert_eq!(safe_name("..\\..\\Windows\\evil.exe"), "evil.exe");
        assert_eq!(safe_name("a/b/c.txt"), "c.txt");
        assert_eq!(safe_name("what?.txt"), "what_.txt");
        assert_eq!(safe_name("trailing. . "), "trailing");
        assert_eq!(safe_name("CON.txt"), "_CON.txt");
        assert_eq!(safe_name("com1"), "_com1");
        assert_eq!(safe_name("computer.txt"), "computer.txt");
        assert_eq!(safe_name(""), "download");
        assert_eq!(safe_name(".."), "download");
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let dir = Path::new("d");
        let taken =
            |names: &'static [&'static str]| move |p: &Path| names.iter().any(|n| p == dir.join(n));
        assert_eq!(unique_path(dir, "a.txt", taken(&[])), dir.join("a.txt"));
        assert_eq!(
            unique_path(dir, "a.txt", taken(&["a.txt", "a (1).txt"])),
            dir.join("a (2).txt")
        );
        assert_eq!(
            unique_path(dir, "README", taken(&["README"])),
            dir.join("README (1)")
        );
        assert_eq!(
            unique_path(dir, ".env", taken(&[".env"])),
            dir.join(".env (1)")
        );
    }
}
