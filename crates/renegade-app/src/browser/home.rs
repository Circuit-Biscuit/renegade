//! The new tab page, `renegade://newtab/`, which is also the home page (docs/specs/experience.md,
//! New tab page; D157): Shield's counts, the personas, recent and frequent pages, the shelf and
//! saved sessions, and import. Its commands come only from that page itself (`from_own_page`).

use super::State;
use crate::{logfile, pages};
use renegade_engine::Engine;
use renegade_store::Setting;
use serde_json::{Value, json};

/// What Shield blocked, kept across starts: "total day today", the day in UTC.
pub const SHIELD_BLOCKED: Setting<String> = Setting::new("shield.blocked");

/// Rows in each of the page's lists.
const LISTED: usize = 8;
/// With fewer pages in the history than this, import leads the page.
const LITTLE_HISTORY: usize = 20;

/// Requests Shield blocked (or answered with a stand-in): in all, and on `day`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Blocked {
    total: u64,
    day: String,
    today: u64,
}

impl Blocked {
    /// From the setting's text; anything unreadable starts again at nothing.
    pub(super) fn from_text(text: &str) -> Self {
        let mut parts = text.split(' ');
        let (Some(total), Some(day), Some(today)) = (parts.next(), parts.next(), parts.next())
        else {
            return Self::default();
        };
        match (total.parse(), today.parse()) {
            (Ok(total), Ok(today)) => Self {
                total,
                day: day.to_owned(),
                today,
            },
            _ => Self::default(),
        }
    }

    pub(super) fn text(&self) -> String {
        format!("{} {} {}", self.total, self.day, self.today)
    }

    /// `n` more blocked on `day`.
    pub(super) fn add(&mut self, n: u64, day: &str) {
        if self.day != day {
            day.clone_into(&mut self.day);
            self.today = 0;
        }
        self.total = self.total.saturating_add(n);
        self.today = self.today.saturating_add(n);
    }

    /// Blocked on `day` (nothing when the last count was another day).
    fn on(&self, day: &str) -> u64 {
        if self.day == day { self.today } else { 0 }
    }
}

fn today() -> String {
    logfile::utc_now()[..10].to_owned()
}

impl<E: Engine> State<E> {
    /// Shield blocked `n` more requests.
    pub(super) fn count_blocked(&mut self, n: u32) {
        if n > 0 {
            self.blocked.add(u64::from(n), &today());
        }
    }

    /// Writes Shield's counts if they changed since the last write: at each page start, so a
    /// crash loses at most the counts of the page in front. ponytail: one setting write a page.
    pub(super) fn save_blocked(&mut self) {
        let text = self.blocked.text();
        if text != self.blocked_saved {
            self.store.set(SHIELD_BLOCKED, &text);
            self.blocked_saved = text;
        }
    }

    /// The new tab page's commands.
    pub(super) fn home_rpc(&mut self, command: &str, body: &Value) -> Value {
        match command {
            "get" => return self.home_json(),
            // The page's own address field: an address or a search, in this tab.
            "go" => {
                let text = body["text"].as_str().unwrap_or_default();
                return self.rpc("go", &json!({ "text": text }));
            }
            // A new tab in a persona (never a burner: one is made with `burner`).
            "newTab" => {
                if body["burner"] == true {
                    self.new_burner_tab();
                } else {
                    let id = body["persona"].as_str().unwrap_or_default();
                    if !self.personas.iter().any(|p| p.id == id && !p.burner) {
                        return json!({ "error": "no such persona" });
                    }
                    self.add_titled_tab(pages::NEW_TAB_URL.into(), String::new(), id.to_owned());
                    self.select(self.tabs.len() - 1);
                    self.focus_address();
                }
            }
            "unshelve" => {
                if let Some(id) = body["id"].as_i64() {
                    self.unshelve(id);
                }
            }
            "reopenWindow" => {
                if let Some(at) = body["closedAt"].as_i64() {
                    self.reopen_window(at);
                }
            }
            "resumeSession" => {
                if let Some(id) = body["id"].as_i64() {
                    self.resume(id);
                }
            }
            "deleteSession" => {
                if let Some(id) = body["id"].as_i64() {
                    self.sessions.retain(|s| s.id != id);
                    self.store.delete_named_session(id);
                }
            }
            _ => return json!({ "error": "no such command" }),
        }
        json!({ "ok": true })
    }

    fn home_json(&self) -> Value {
        let now = super::now();
        let personas: Vec<Value> = (self.personas.iter())
            .filter(|p| !p.burner)
            .map(
                |p| json!({ "id": p.id, "label": p.label, "colour": p.colour, "symbol": p.symbol }),
            )
            .collect();
        let recent: Vec<Value> = (self.history.recent(LISTED).into_iter())
            .map(|p| json!({ "url": p.url, "title": p.title }))
            .collect();
        let frequent: Vec<Value> = (self.history.frequent(now, LISTED).into_iter())
            .map(|(url, title)| json!({ "url": url, "title": title }))
            .collect();
        let shelf: Vec<Value> = (self.shelf.iter().rev().take(LISTED))
            .map(|s| json!({ "id": s.item.id, "url": s.item.url, "title": s.item.title }))
            .collect();
        let sessions: Vec<Value> = (self.sessions.iter().rev().take(LISTED))
            .map(|s| json!({ "id": s.id, "name": s.name, "count": s.tabs.len(), "summary": s.summary }))
            .collect();
        json!({
            "shield": { "today": self.blocked.on(&today()), "total": self.blocked.total },
            "personas": personas,
            "recent": recent,
            "frequent": frequent,
            "shelf": shelf,
            "closedWindows": self.closed_windows_json(),
            "sessions": sessions,
            "littleHistory": self.history.pages().len() < LITTLE_HISTORY,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Blocked;

    #[test]
    fn shields_counts_start_a_new_day_and_survive_a_restart() {
        let mut blocked = Blocked::from_text("");
        blocked.add(3, "2026-11-29");
        blocked.add(2, "2026-11-30");
        blocked.add(4, "2026-11-30");
        assert_eq!(blocked.text(), "9 2026-11-30 6");
        assert_eq!(blocked.on("2026-11-30"), 6);
        assert_eq!(blocked.on("2026-12-01"), 0);
        assert_eq!(Blocked::from_text(&blocked.text()), blocked);
        assert_eq!(Blocked::from_text("9 x"), Blocked::default());
        assert_eq!(Blocked::from_text("nine 2026-11-30 6"), Blocked::default());
    }
}
