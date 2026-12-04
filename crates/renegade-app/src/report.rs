//! "Report this page" (docs/specs/shield.md): the page's address, every request it made with
//! what Shield did with each, the user's note, and the page's HTML, kept in
//! `<profile>/reports/<time>-<site>/` to be turned into a fixture (the `fixture` tool) or a fix.
//! Nothing is uploaded.

use renegade_engine::{Request, Verdict};
use renegade_shield::{type_name, verdict_name};
use serde_json::{Value, json};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// The longest note kept, in characters.
pub const NOTE_MAX: usize = 2000;

pub struct Report<'a> {
    /// `ad` (an ad got through) or `broken` (the page does not work).
    pub kind: &'a str,
    pub note: &'a str,
    pub url: &'a str,
    pub title: &'a str,
    pub site: &'a str,
    /// Shield was paused on the site.
    pub paused: bool,
    /// The filter lists that were on.
    pub lists: Vec<String>,
    pub requests: &'a [(Request, Verdict)],
    /// Requests the page made past what its log keeps.
    pub not_kept: u32,
    /// Shield was paused on the page itself.
    pub page_paused: bool,
    /// Elements layer 2 hid or changed, by rule, in every frame.
    pub hidden: Vec<(String, u32)>,
    /// Hidden ad frames layer 2 stopped.
    pub frames_stopped: u32,
    /// The page's cookie banners and what Cookie Monster did with each.
    pub consent: Vec<Value>,
}

/// Saves `report` in a new folder in `dir` (made if missing) and returns the folder.
/// `report.json` is written whole; the page's HTML follows with [`save_html`].
pub fn save(dir: &Path, report: &Report) -> io::Result<PathBuf> {
    let time = crate::logfile::utc_now();
    // A folder name on any system: `2026-11-23_09-41-07.120-news.example`.
    let site: String = report
        .site
        .chars()
        .map(|c| match c {
            'a'..='z' | '0'..='9' | '.' | '-' => c,
            _ => '_',
        })
        .collect();
    let folder = dir.join(format!(
        "{}-{site}",
        time.replace(' ', "_").replace(':', "-")
    ));
    fs::create_dir_all(dir)?;
    fs::create_dir(&folder)?;
    let requests: Vec<Value> = report
        .requests
        .iter()
        .map(|(request, verdict)| {
            json!({
                "url": request.url,
                "method": request.method,
                "source": request.source,
                "type": type_name(request.kind),
                "verdict": verdict_name(verdict),
            })
        })
        .collect();
    let json = json!({
        "kind": report.kind,
        "note": report.note,
        "time": format!("{time} UTC"),
        "url": report.url,
        "title": report.title,
        "paused": report.paused,
        "lists": report.lists,
        "requests": requests,
        "requestsNotKept": report.not_kept,
        "pagePaused": report.page_paused,
        "hidden": report
            .hidden
            .iter()
            .map(|(rule, elements)| json!({ "rule": rule, "elements": elements }))
            .collect::<Vec<_>>(),
        "framesStopped": report.frames_stopped,
        "consent": report.consent,
    });
    let text = serde_json::to_string_pretty(&json).map_err(io::Error::other)?;
    fs::write(folder.join("report.json"), text)?;
    Ok(folder)
}

/// Adds the page's HTML, as the engine serialized its live DOM, to a saved report.
pub fn save_html(folder: &Path, html: &str) -> io::Result<()> {
    fs::write(folder.join("page.html"), html)
}
