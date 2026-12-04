//! The downloads list (docs/specs/downloads.md, D172): every download of the last 90 days, kept
//! in the store, with this run's progress on top. A burner's downloads are listed while the
//! burner lives and never written.

use renegade_engine::{Download, DownloadState, ViewId};
use renegade_store::{DownloadRow, DownloadStatus, DownloadWrite};
use serde_json::{Value, json};
use std::path::Path;

/// How long the list keeps a download, from its start.
pub const KEEP_DAYS: i64 = 90;

pub struct Entry {
    pub row: DownloadRow,
    /// The engine's id, for one of this run's.
    pub engine: Option<u32>,
    /// The tab it came from, for one of this run's.
    pub view: Option<ViewId>,
    received: u64,
    total: u64,
    speed: u64,
    pub paused: bool,
    /// A burner's: never written, and gone with its burner.
    burner: bool,
    /// Its file was missing when the list was last opened.
    deleted: bool,
}

impl Entry {
    pub fn running(&self) -> bool {
        self.row.state == DownloadStatus::InProgress
    }

    pub fn done(&self) -> bool {
        self.row.state == DownloadStatus::Done
    }

    /// Its state as the pages show it: a missing file is "deleted", a paused one "paused".
    fn state_name(&self) -> &'static str {
        match self.row.state {
            DownloadStatus::Done if self.deleted => "deleted",
            DownloadStatus::Done => "done",
            DownloadStatus::InProgress if self.paused => "paused",
            DownloadStatus::InProgress => "inProgress",
            DownloadStatus::Cancelled => "cancelled",
            DownloadStatus::Failed | DownloadStatus::Removed => "failed",
        }
    }
}

/// Where a new download came from: its tab's site and persona.
pub struct Origin {
    pub site: String,
    pub persona: String,
    pub burner: bool,
}

/// The list, newest first.
#[derive(Default)]
pub struct Downloads {
    entries: Vec<Entry>,
    next_id: i64,
}

fn status(state: DownloadState) -> DownloadStatus {
    match state {
        DownloadState::InProgress => DownloadStatus::InProgress,
        DownloadState::Done => DownloadStatus::Done,
        DownloadState::Failed => DownloadStatus::Failed,
        DownloadState::Cancelled => DownloadStatus::Cancelled,
    }
}

impl Downloads {
    /// The list as the store kept it (pruned and newest first), without the removed rows.
    pub fn new(rows: Vec<DownloadRow>) -> Self {
        let next_id = rows.iter().map(|r| r.id).max().unwrap_or(0) + 1;
        let entries = (rows.into_iter())
            .filter(|r| r.state != DownloadStatus::Removed)
            .map(|row| Entry {
                received: row.size.max(0) as u64,
                total: row.size.max(0) as u64,
                row,
                engine: None,
                view: None,
                speed: 0,
                paused: false,
                burner: false,
                deleted: false,
            })
            .collect();
        Self { entries, next_id }
    }

    pub fn get(&self, id: i64) -> Option<&Entry> {
        self.entries.iter().find(|e| e.row.id == id)
    }

    /// Whether this run has had a download (the toolbar button shows from then on).
    pub fn any_this_run(&self) -> bool {
        self.entries.iter().any(|e| e.engine.is_some())
    }

    /// The engine reported `d`; `origin` is asked for a new one. Returns what to write: a new
    /// download, or a change of state, name or place; progress alone is not written.
    pub fn update(
        &mut self,
        d: Download,
        origin: impl FnOnce() -> Origin,
        now: i64,
    ) -> Option<DownloadWrite> {
        let state = status(d.state);
        let index = match self.entries.iter().position(|e| e.engine == Some(d.id)) {
            Some(index) => index,
            None => {
                let origin = origin();
                let id = self.next_id;
                self.next_id += 1;
                let row = DownloadRow {
                    id,
                    url: d.url.clone(),
                    name: String::new(),
                    path: String::new(),
                    size: 0,
                    mime: d.mime.clone(),
                    site: origin.site,
                    persona: origin.persona,
                    started_at: now,
                    ended_at: None,
                    state: DownloadStatus::InProgress,
                };
                let entry = Entry {
                    row,
                    engine: Some(d.id),
                    view: Some(d.view),
                    received: 0,
                    total: 0,
                    speed: 0,
                    paused: false,
                    burner: origin.burner,
                    deleted: false,
                };
                self.entries.insert(0, entry);
                0
            }
        };
        let entry = &mut self.entries[index];
        let path = d.path.to_string_lossy().into_owned();
        let changed =
            entry.row.name != d.name || entry.row.path != path || entry.row.state != state;
        (entry.received, entry.total, entry.speed) = (d.received, d.total, d.speed);
        entry.paused = d.paused && state == DownloadStatus::InProgress;
        entry.row.name = d.name;
        entry.row.path = path;
        if !d.mime.is_empty() {
            entry.row.mime = d.mime;
        }
        entry.row.size = i64::try_from(d.total.max(d.received)).unwrap_or(i64::MAX);
        if changed && state != DownloadStatus::InProgress {
            entry.row.ended_at = Some(now);
        }
        entry.row.state = state;
        (changed && !entry.burner).then(|| DownloadWrite::Save(entry.row.clone()))
    }

    /// Download `id` is taken off the list (its file stays); not one that runs.
    pub fn remove(&mut self, id: i64) -> Option<DownloadWrite> {
        let index = (self.entries.iter()).position(|e| e.row.id == id && !e.running())?;
        let entry = self.entries.remove(index);
        let row = DownloadRow {
            state: DownloadStatus::Removed,
            ..entry.row
        };
        (!entry.burner).then_some(DownloadWrite::Save(row))
    }

    /// Clear history: the downloads begun before `before` go (`i64::MAX`: all), but not one
    /// that runs. The files stay.
    pub fn clear(&mut self, before: i64) -> DownloadWrite {
        self.entries
            .retain(|e| e.running() || e.row.started_at >= before);
        DownloadWrite::Clear(before)
    }

    /// The downloads of burners that are gone: `alive` says whether a persona still is.
    pub fn forget_burners(&mut self, alive: impl Fn(&str) -> bool) {
        self.entries.retain(|e| !e.burner || alive(&e.row.persona));
    }

    /// Notes which finished files are no longer where they were saved ("Deleted").
    pub fn check_files(&mut self) {
        for entry in self.entries.iter_mut().filter(|e| e.done()) {
            entry.deleted = !Path::new(&entry.row.path).is_file();
        }
    }

    /// The list for the downloads page.
    pub fn json(&self) -> Value {
        let rows: Vec<Value> = (self.entries.iter())
            .map(|e| {
                json!({
                    "id": e.row.id,
                    "name": e.row.name,
                    "url": e.row.url,
                    "site": e.row.site,
                    "mime": e.row.mime,
                    "size": e.row.size,
                    "received": e.received,
                    "total": e.total,
                    "speed": e.speed,
                    "state": e.state_name(),
                    "startedAt": e.row.started_at,
                    "burner": e.burner,
                })
            })
            .collect();
        Value::Array(rows)
    }

    /// What the toolbar button shows: how many run, their progress, and the newest download.
    pub fn summary(&self) -> Value {
        if !self.any_this_run() {
            return Value::Null;
        }
        let running: Vec<&Entry> = self.entries.iter().filter(|e| e.running()).collect();
        let newest = self.entries.iter().find(|e| e.engine.is_some());
        json!({
            "running": running.len(),
            "received": running.iter().map(|e| e.received).sum::<u64>(),
            "total": running.iter().map(|e| e.total).sum::<u64>(),
            // A size not known yet: no bar, a busy ring.
            "unknown": running.iter().any(|e| e.total == 0),
            "newest": newest.map(|e| json!({ "id": e.row.id, "name": e.row.name, "state": e.state_name() })),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn download(id: u32, received: u64, state: DownloadState) -> Download {
        Download {
            id,
            view: ViewId(3),
            url: format!("https://files.example/{id}.zip"),
            mime: "application/zip".into(),
            name: format!("{id}.zip"),
            path: format!("C:\\nowhere\\{id}.zip").into(),
            received,
            total: 100,
            speed: 50,
            paused: false,
            state,
        }
    }

    fn origin(burner: bool) -> impl FnOnce() -> Origin {
        move || Origin {
            site: "example.org".into(),
            persona: if burner { "burner-1" } else { "work" }.into(),
            burner,
        }
    }

    fn saved(write: Option<DownloadWrite>) -> DownloadRow {
        match write {
            Some(DownloadWrite::Save(row)) => row,
            other => panic!("expected a save, got {other:?}"),
        }
    }

    #[test]
    fn a_download_is_written_when_it_starts_and_when_it_ends_not_on_progress() {
        let mut list = Downloads::new(Vec::new());
        let row = saved(list.update(
            download(7, 10, DownloadState::InProgress),
            origin(false),
            1_000,
        ));
        assert_eq!(
            (row.id, row.state, row.site.as_str()),
            (1, DownloadStatus::InProgress, "example.org")
        );
        assert_eq!(row.started_at, 1_000);
        assert!(
            list.update(
                download(7, 50, DownloadState::InProgress),
                origin(false),
                1_500
            )
            .is_none()
        );
        let paused = Download {
            paused: true,
            ..download(7, 60, DownloadState::InProgress)
        };
        assert!(list.update(paused, origin(false), 1_600).is_none());
        assert_eq!(list.json()[0]["state"], "paused");
        let row = saved(list.update(download(7, 100, DownloadState::Done), origin(false), 2_000));
        assert_eq!(
            (row.state, row.size, row.ended_at),
            (DownloadStatus::Done, 100, Some(2_000))
        );
        // A second one goes on top, with the next id.
        let row = saved(list.update(download(8, 0, DownloadState::Failed), origin(false), 3_000));
        assert_eq!(row.id, 2);
        assert_eq!(list.json()[0]["state"], "failed");
        // The file of the first is not there: Deleted, once checked.
        assert_eq!(list.json()[1]["state"], "done");
        list.check_files();
        assert_eq!(list.json()[1]["state"], "deleted");
    }

    #[test]
    fn ids_go_on_from_the_kept_list_and_removed_rows_stay_hidden() {
        let mut list = Downloads::new(Vec::new());
        let done = saved(list.update(download(1, 100, DownloadState::Done), origin(false), 10));
        let removed = DownloadRow {
            id: 9,
            state: DownloadStatus::Removed,
            ..done.clone()
        };
        let mut list = Downloads::new(vec![removed, done]);
        assert_eq!(list.json().as_array().unwrap().len(), 1);
        assert!(!list.any_this_run() && list.summary().is_null());
        let row = saved(list.update(download(1, 0, DownloadState::InProgress), origin(false), 20));
        assert_eq!(row.id, 10);
    }

    #[test]
    fn remove_and_clear_keep_what_runs() {
        let mut list = Downloads::new(Vec::new());
        list.update(download(1, 100, DownloadState::Done), origin(false), 10);
        list.update(
            download(2, 10, DownloadState::InProgress),
            origin(false),
            20,
        );
        list.update(download(3, 100, DownloadState::Done), origin(false), 30);
        assert!(
            list.remove(2).is_none(),
            "a running download is cancelled first"
        );
        let row = saved(list.remove(1));
        assert_eq!(row.state, DownloadStatus::Removed);
        assert!(list.get(1).is_none());
        assert_eq!(list.clear(i64::MAX), DownloadWrite::Clear(i64::MAX));
        let ids: Vec<i64> = list.entries.iter().map(|e| e.row.id).collect();
        assert_eq!(ids, [2]);
        assert_eq!(list.summary()["running"], 1);
    }

    #[test]
    fn a_burners_downloads_are_never_written_and_go_with_it() {
        let mut list = Downloads::new(Vec::new());
        assert!(
            list.update(download(1, 0, DownloadState::InProgress), origin(true), 10)
                .is_none()
        );
        assert!(
            list.update(download(1, 100, DownloadState::Done), origin(true), 20)
                .is_none()
        );
        list.update(download(2, 100, DownloadState::Done), origin(false), 30);
        assert!(list.remove(1).is_none());
        list.update(download(3, 100, DownloadState::Done), origin(true), 40);
        assert_eq!(list.json()[0]["burner"], true);
        list.forget_burners(|_| true);
        assert_eq!(list.entries.len(), 2);
        list.forget_burners(|persona| persona != "burner-1");
        assert_eq!(list.json().as_array().unwrap().len(), 1);
        assert_eq!(list.json()[0]["burner"], false);
    }
}
