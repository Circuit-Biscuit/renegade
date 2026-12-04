//! The address bar's list (docs/specs/tabs-and-omnibox.md, The list): what the shell's address
//! bar typed, the rows `renegade-nav` composed for it, and the list's window over the tab (D16),
//! which shows `renegade://shell/list.html` and is never given the keyboard. The shell keeps the
//! keyboard and says which row the arrow keys chose; the list page says which row was clicked.
//! After the history's rows come commands, when the input reads like one, and search suggestions,
//! when they are on.

use renegade_engine::{Rect, ViewId};
use renegade_nav::Item;
use serde_json::{Value, json};
use std::collections::HashMap;

/// Rows kept for search suggestions, at the bottom, when they are on. They come after the rest
/// is shown, so they only ever add rows below it.
pub const SUGGESTIONS: usize = 3;

/// What the address bar can do besides going somewhere (the spec's row 5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    NewTab,
    Burner,
    CloseTab,
    PauseShield,
    Settings,
    Split,
    Unsplit,
    Triage,
    SaveWindow,
}

impl Command {
    const ALL: [Command; 9] = [
        Command::NewTab,
        Command::Burner,
        Command::CloseTab,
        Command::PauseShield,
        Command::Settings,
        Command::Split,
        Command::Unsplit,
        Command::Triage,
        Command::SaveWindow,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Command::NewTab => "New tab",
            Command::Burner => "Open this page in a burner tab",
            Command::CloseTab => "Close this tab",
            Command::PauseShield => "Pause Shield on this site",
            Command::Settings => "Open settings",
            Command::Split => "Split view with the last tab",
            Command::Unsplit => "End split view",
            Command::Triage => "Triage tabs",
            Command::SaveWindow => "Save all tabs as a session",
        }
    }

    /// The name of the shortcut that does the same (Settings › Shortcuts), if one does.
    pub fn shortcut(self) -> Option<&'static str> {
        match self {
            Command::NewTab => Some("newTab"),
            Command::CloseTab => Some("closeTab"),
            _ => None,
        }
    }

    /// The commands `input` asks for: after `>`, those whose name has every word typed (all of
    /// them for `>` alone); otherwise the same, but only for three letters or more, so that a
    /// command never crowds out what an address is starting to be.
    pub fn matching(input: &str) -> Vec<Command> {
        let input = input.trim().to_lowercase();
        let (asked, text) = match input.strip_prefix('>') {
            Some(rest) => (true, rest.trim().to_owned()),
            None => (false, input),
        };
        if !asked && text.chars().count() < 3 {
            return Vec::new();
        }
        let fits = |command: &Command| {
            let name = command.name().to_lowercase();
            let words: Vec<&str> = name.split_whitespace().collect();
            (text.split_whitespace()).all(|typed| words.iter().any(|w| w.starts_with(typed)))
        };
        Self::ALL.into_iter().filter(fits).collect()
    }
}

/// A row of the list.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// From the history and the open tabs (renegade-nav).
    Item(Item),
    Command(Command),
    /// A tab on the shelf: picked, it is restored.
    Shelved {
        id: i64,
        url: String,
        title: String,
    },
    /// A bookmark: picked, the showing tab goes there.
    Bookmark {
        url: String,
        title: String,
    },
    /// A session the user saved: picked, its tabs open again.
    Session {
        id: i64,
        name: String,
        count: usize,
    },
    /// A search suggestion: a search for this text.
    Search(String),
    /// A page of the history near what was typed by meaning (AI, D82).
    Recall {
        url: String,
        title: String,
    },
}

/// The list's page, from the shell.
pub const LIST_URL: &str = "renegade://shell/list.html";

/// Rows in the list. ponytail: the spec's "up to twenty" setting comes when someone asks.
pub const ROWS: usize = 8;

/// One row's height, and the list's padding above and below, in DIP: as `ui/list.css` draws them.
pub const ROW_HEIGHT: i32 = 32;
pub const PADDING: i32 = 4;

#[derive(Default)]
pub struct Omnibox {
    /// The list's window, made the first time there is something to list.
    pub popup: Option<ViewId>,
    pub visible: bool,
    /// What was typed (without the inline completion).
    pub typed: String,
    pub items: Vec<Row>,
    /// The row the arrow keys chose.
    pub selected: Option<usize>,
    /// The search suggestions asked for `typed`, by fetch id; any other answer is late.
    pub asking: Option<u64>,
    /// Where the list goes: the address bar's left, bottom and width (see [`Omnibox::rect`]).
    pub anchor: Value,
    /// The label of each persona that has a row of its own: its account there, or its name.
    pub labels: HashMap<String, String>,
    /// The key of each command that has one, as its row shows it (see [`Command::shortcut`]).
    pub keys: HashMap<&'static str, String>,
}

impl Omnibox {
    /// The rows as the shell and the list page show them.
    pub fn rows(&self) -> Value {
        let rows: Vec<Value> = self
            .items
            .iter()
            .map(|row| match row {
                Row::Item(Item {
                    url,
                    title,
                    persona,
                    ..
                }) => {
                    let label = persona.as_ref().and_then(|p| self.labels.get(p));
                    json!({ "title": title, "url": url, "kind": "destination", "persona": label })
                }
                Row::Command(command) => {
                    let key = command.shortcut().and_then(|name| self.keys.get(name));
                    json!({ "title": command.name(), "kind": "command", "key": key })
                }
                Row::Shelved { url, title, .. } => {
                    json!({ "title": title, "url": url, "kind": "shelf" })
                }
                Row::Bookmark { url, title } => {
                    json!({ "title": title, "url": url, "kind": "bookmark" })
                }
                Row::Session { name, count, .. } => {
                    let url = format!("{count} tab{}", if *count == 1 { "" } else { "s" });
                    json!({ "title": name, "url": url, "kind": "session" })
                }
                Row::Search(text) => json!({ "title": text, "kind": "search" }),
                Row::Recall { url, title } => {
                    json!({ "title": title, "url": url, "kind": "recall" })
                }
            })
            .collect();
        json!({ "type": "rows", "rows": rows, "selected": self.selected })
    }

    /// Where the list goes: under the address bar, as wide, as tall as its rows. `anchor` is the
    /// address bar's left, bottom and width in the shell's DIP.
    pub fn rect(&self, anchor: &Value) -> Rect {
        let field = |name: &str| {
            anchor[name]
                .as_f64()
                .map_or(0, |v| v.round().max(0.0) as i32)
        };
        let rows = i32::try_from(self.items.len()).unwrap_or(0);
        Rect {
            x: field("x"),
            y: field("y"),
            width: field("width"),
            height: rows * ROW_HEIGHT + 2 * PADDING,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_asked_for_with_a_word_of_theirs_or_with_a_caret() {
        assert_eq!(Command::matching(">").len(), Command::ALL.len());
        assert_eq!(Command::matching("> burn"), [Command::Burner]);
        assert_eq!(Command::matching("new"), [Command::NewTab]);
        assert_eq!(Command::matching("Close TAB"), [Command::CloseTab]);
        assert_eq!(Command::matching("pause shield"), [Command::PauseShield]);
        // Too short to read as a command, or words no command has.
        assert!(Command::matching("ne").is_empty());
        assert!(Command::matching("news today").is_empty());
        assert!(Command::matching("").is_empty());
    }

    #[test]
    fn a_command_row_shows_its_key() {
        let mut omnibox = Omnibox {
            items: vec![
                Row::Command(Command::NewTab),
                Row::Command(Command::Settings),
            ],
            ..Default::default()
        };
        omnibox.keys.insert("newTab", "Ctrl+T".into());
        let rows = omnibox.rows();
        assert_eq!(rows["rows"][0]["key"], "Ctrl+T");
        assert!(rows["rows"][1]["key"].is_null());
    }
}
