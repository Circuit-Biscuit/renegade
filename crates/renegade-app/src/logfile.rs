//! Renegade's log: `<profile>/logs/renegade.log`, local only (ARCHITECTURE §10). Level from
//! `RENEGADE_LOG` (error, warn, info, debug, trace; info by default). Below debug, nothing that
//! records browsing goes in: messages carry no titles by convention, and URLs are cut to their
//! scheme here. At debug and trace they are written as they are, and the docs say so.
//!
//! Each line is written straight to the file, unbuffered, so the lines before a crash are on
//! disk. When the file passes `MAX_BYTES` it becomes `renegade.1.log` (replacing the old one):
//! two files at most.

use std::{
    borrow::Cow,
    fs::{File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_BYTES: u64 = 1024 * 1024;

pub struct FileLog {
    level: log::LevelFilter,
    path: PathBuf,
    max_bytes: u64,
    /// The open file and how much is in it; `None` if it could not be opened.
    file: Mutex<Option<(File, u64)>>,
}

impl FileLog {
    fn open(dir: &Path, level: log::LevelFilter, max_bytes: u64) -> Self {
        let path = dir.join("renegade.log");
        let file = std::fs::create_dir_all(dir)
            .and_then(|()| OpenOptions::new().create(true).append(true).open(&path))
            .ok()
            .map(|f| {
                let len = f.metadata().map(|m| m.len()).unwrap_or(0);
                (f, len)
            });
        Self {
            level,
            path,
            max_bytes,
            file: Mutex::new(file),
        }
    }

    fn write_line(&self, line: &str) {
        let mut guard = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        let Some((file, len)) = guard.as_mut() else {
            return;
        };
        if *len > 0 && *len + line.len() as u64 > self.max_bytes {
            // ponytail: one old file kept; more only if someone needs a longer past.
            let old = self.path.with_file_name("renegade.1.log");
            let reopened = std::fs::rename(&self.path, &old).and_then(|()| {
                OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&self.path)
            });
            if let Ok(fresh) = reopened {
                *file = fresh;
                *len = 0;
            }
        }
        if file.write_all(line.as_bytes()).is_ok() {
            *len += line.len() as u64;
        }
    }
}

impl log::Log for FileLog {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= self.level
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let message = record.args().to_string();
        let message = if self.level >= log::LevelFilter::Debug {
            Cow::Borrowed(message.as_str())
        } else {
            redact(&message)
        };
        let line = format!(
            "{} {:5} {}: {}\n",
            utc_now(),
            record.level(),
            record.target(),
            message
        );
        eprint!("{line}");
        self.write_line(&line);
    }

    fn flush(&self) {}
}

/// The level `RENEGADE_LOG` asks for; info if it is not set or not a level.
pub fn level_from(var: Option<&str>) -> log::LevelFilter {
    var.and_then(|v| v.parse().ok())
        .unwrap_or(log::LevelFilter::Info)
}

/// Starts logging into `dir`, and records a panic before the program ends with it.
pub fn init(dir: &Path, level: log::LevelFilter) {
    let logger = Box::leak(Box::new(FileLog::open(dir, level, MAX_BYTES)));
    if log::set_logger(logger).is_ok() {
        log::set_max_level(level);
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!("panic: {info}");
        previous(info);
    }));
}

/// `message` with every URL cut to its scheme: `https://…`. A URL is a word with `://` in it.
pub fn redact(message: &str) -> Cow<'_, str> {
    if !message.contains("://") {
        return Cow::Borrowed(message);
    }
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    while let Some(at) = rest.find("://") {
        let mut end = rest[at..]
            .find(|c: char| c.is_whitespace() || "\"'<>)]}".contains(c))
            .map_or(rest.len(), |i| at + i);
        // Punctuation that ends a sentence is not part of the URL.
        while end > at + 3 && rest[..end].ends_with(['.', ',', ':', ';', '!', '?']) {
            end -= 1;
        }
        out.push_str(&rest[..at + 3]);
        out.push('…');
        rest = &rest[end..];
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// Now, in UTC, as `2026-11-22 21:05:09.123`.
pub(crate) fn utc_now() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format_utc(now.as_secs(), now.subsec_millis())
}

fn format_utc(secs: u64, millis: u32) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Days to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}.{millis:03}",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use log::Log;

    #[test]
    fn urls_are_cut_to_their_scheme() {
        assert_eq!(redact("no address here"), "no address here");
        assert_eq!(
            redact("refused renegade://settings/rpc/x?a=b: not from that page"),
            "refused renegade://…: not from that page"
        );
        assert_eq!(
            redact("load https://example.org/private?q=1 failed (\"http://a.test/\")"),
            "load https://… failed (\"http://…\")"
        );
        assert_eq!(
            redact("view-source:https://a.test/x"),
            "view-source:https://…"
        );
    }

    #[test]
    fn below_debug_the_file_holds_no_url_and_at_debug_it_does() {
        let dir = std::env::temp_dir().join(format!("renegade-log-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let record = |log: &FileLog, level: log::Level| {
            log.log(
                &log::Record::builder()
                    .level(level)
                    .target("t")
                    .args(format_args!("opened https://secret.test/page"))
                    .build(),
            )
        };
        let info = FileLog::open(&dir, log::LevelFilter::Info, MAX_BYTES);
        record(&info, log::Level::Warn);
        record(&info, log::Level::Debug);
        let text = std::fs::read_to_string(dir.join("renegade.log")).unwrap();
        assert!(text.contains("WARN  t: opened https://…"));
        assert!(!text.contains("secret") && text.lines().count() == 1);
        drop(info);
        let debug = FileLog::open(&dir, log::LevelFilter::Debug, MAX_BYTES);
        record(&debug, log::Level::Debug);
        let text = std::fs::read_to_string(dir.join("renegade.log")).unwrap();
        assert!(text.contains("DEBUG t: opened https://secret.test/page"));
        drop(debug);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_full_file_rolls_over_to_one_old_file() {
        let dir = std::env::temp_dir().join(format!("renegade-roll-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let log = FileLog::open(&dir, log::LevelFilter::Info, 100);
        for i in 0..10 {
            log.write_line(&format!("line {i} with some padding to fill it\n"));
        }
        let current = std::fs::read_to_string(dir.join("renegade.log")).unwrap();
        let old = std::fs::read_to_string(dir.join("renegade.1.log")).unwrap();
        assert!(current.len() <= 100 && old.len() <= 100);
        assert!(current.ends_with("line 9 with some padding to fill it\n"));
        assert!(old.contains("line 7") && !old.contains("line 0"));
        assert!(!dir.join("renegade.2.log").exists());
        drop(log);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn times_are_utc_dates() {
        assert_eq!(format_utc(0, 0), "1970-01-01 00:00:00.000");
        assert_eq!(format_utc(1_795_385_109, 123), "2026-11-22 22:05:09.123");
        assert_eq!(format_utc(951_782_400, 5), "2000-02-29 00:00:00.005");
    }

    #[test]
    fn the_level_comes_from_renegade_log() {
        assert_eq!(level_from(None), log::LevelFilter::Info);
        assert_eq!(level_from(Some("debug")), log::LevelFilter::Debug);
        assert_eq!(level_from(Some("nonsense")), log::LevelFilter::Info);
    }
}
