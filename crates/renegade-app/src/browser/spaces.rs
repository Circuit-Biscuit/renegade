//! Spaces (D171, docs/specs/tabs-and-omnibox.md, Spaces): named sets of tabs, each with a symbol,
//! a colour and, if the user picks one, the persona its new tabs open as. A window shows one
//! space at a time, and a space shows in one window at most. The spaces no window shows are
//! parked: their tabs wait as saved tabs, saved with the session (D163), and load only once
//! shown, as restored tabs do.

use super::{Kind, Shelved, State, now, pages, scroll_back, tab_groups};
use renegade_engine::Engine;
use renegade_store::{SavedTab, Session, ShelfItem, ShelfWrite, Space};
use serde_json::{Value, json};
use std::collections::HashMap;

/// The symbols new spaces take in turn, until the user picks another.
const SYMBOLS: [&str; 8] = ["🏠", "💼", "🎮", "📚", "🛒", "🎵", "🧪", "🌙"];

/// `symbol` as the shell sent it: at most 16 characters, as a persona's (D158).
fn clean_symbol(symbol: &str) -> String {
    symbol.trim().chars().take(16).collect()
}

/// Whether a parked space holds nothing worth a window of its own: no tab but new tab pages.
pub(super) fn blank(session: &Session) -> bool {
    (session.tabs.iter()).all(|t| pages::is_page(&t.url, "newtab"))
}

impl<E: Engine> State<E> {
    /// A new space, last; an empty name or symbol, or an unknown colour or persona, takes the
    /// default. The first space is "Main". Its id.
    pub(super) fn add_space(
        &mut self,
        name: &str,
        symbol: &str,
        colour: &str,
        persona: Option<String>,
    ) -> i64 {
        let n = self.spaces.len();
        let id = self.spaces.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        let name = match tab_groups::clean_name(name) {
            name if !name.is_empty() => name,
            _ if n == 0 => "Main".to_owned(),
            _ => format!("Space {}", n + 1),
        };
        let symbol = match clean_symbol(symbol) {
            symbol if !symbol.is_empty() => symbol,
            _ => SYMBOLS[n % SYMBOLS.len()].to_owned(),
        };
        let colour = tab_groups::colour(colour)
            .unwrap_or(tab_groups::COLOURS[n % tab_groups::COLOURS.len()]);
        let persona = self.space_persona(persona);
        self.spaces.push(Space {
            id,
            name,
            symbol,
            colour: colour.to_owned(),
            persona,
        });
        self.store.save_spaces(self.spaces.clone());
        id
    }

    /// `persona` if it is one a space may open tabs as: a persona that is not a burner.
    fn space_persona(&self, persona: Option<String>) -> Option<String> {
        persona.filter(|id| self.personas.iter().any(|p| p.id == *id && !p.burner))
    }

    /// Space `id` renamed, its symbol, colour and persona changed; empty fields keep theirs.
    pub(super) fn edit_space(
        &mut self,
        id: i64,
        name: &str,
        symbol: &str,
        colour: &str,
        persona: Option<String>,
    ) {
        let persona = self.space_persona(persona);
        let Some(space) = self.spaces.iter_mut().find(|s| s.id == id) else {
            return;
        };
        let name = tab_groups::clean_name(name);
        if !name.is_empty() {
            space.name = name;
        }
        let symbol = clean_symbol(symbol);
        if !symbol.is_empty() {
            space.symbol = symbol;
        }
        if let Some(colour) = tab_groups::colour(colour) {
            space.colour = colour.to_owned();
        }
        space.persona = persona;
        self.store.save_spaces(self.spaces.clone());
    }

    /// Space `id` one place earlier (`step` < 0) or later in the row.
    pub(super) fn move_space(&mut self, id: i64, step: i64) {
        let Some(at) = self.spaces.iter().position(|s| s.id == id) else {
            return;
        };
        let to = match step < 0 {
            true => at.checked_sub(1),
            false => Some(at + 1).filter(|&to| to < self.spaces.len()),
        };
        if let Some(to) = to {
            self.spaces.swap(at, to);
            self.store.save_spaces(self.spaces.clone());
        }
    }

    /// The persona new tabs in this window's space open as, if it has one still known.
    pub(super) fn space_default_persona(&self) -> Option<String> {
        let space = self
            .space
            .and_then(|id| self.spaces.iter().find(|s| s.id == id));
        (space.and_then(|s| s.persona.clone()))
            .filter(|id| self.personas.iter().any(|p| p.id == *id))
    }

    /// The persona a new tab opens as: the space's, if it has one, else the showing tab's.
    pub(super) fn new_tab_persona(&self) -> String {
        (self.space_default_persona()).unwrap_or_else(|| self.current_persona())
    }

    /// This window shows space `id` (D171): its own tabs are parked as they are, with their
    /// groups and the tab that showed, and the space's come instead, loading once shown. A space
    /// another window shows: that window comes to the front instead.
    pub(super) fn switch_space(&mut self, id: i64) {
        if self.space == Some(id) || self.peek.is_some() || !self.spaces.iter().any(|s| s.id == id)
        {
            return;
        }
        if let Some(shell) = self.shell_showing(id) {
            self.engine.activate_window(shell);
            return;
        }
        let target = match self.parked.iter().position(|p| p.space == Some(id)) {
            Some(at) => self.parked.remove(at),
            None => Session::default(),
        };
        let leaving = Session {
            window: None,
            parked: true,
            ..self.window_session()
        };
        self.parked.push(leaving);
        self.space = Some(id);
        self.replace_tabs(target.tabs, target.active);
        self.changed();
    }

    /// The window's tabs closed without a trace (they are parked, not closed: no shelf, no
    /// site rules for closing) and `saved` in their place, tab `active` showing; a new tab if
    /// there is none. New tabs come first, so the window is never left without one.
    fn replace_tabs(&mut self, saved: Vec<SavedTab>, active: usize) {
        let persona = self.new_tab_persona();
        if let Some(view) = self.page_fullscreen {
            self.engine.exit_page_fullscreen(view);
            self.page_fullscreen_changed(view, false);
        }
        (self.split, self.duplicate, self.triage_undo) = (None, None, None);
        self.hide_list();
        let old = std::mem::take(&mut self.tabs);
        self.groups.clear();
        if let Some(view) = old.get(self.active).map(|t| t.view) {
            self.engine.set_visible(view, false);
            self.history.shown(view.0, false, now());
        }
        self.lazy_tabs(saved);
        if self.tabs.is_empty() {
            self.add_titled_tab(pages::NEW_TAB_URL.into(), String::new(), persona);
        }
        for tab in old {
            let view = tab.view;
            self.cache_off.remove(&view);
            self.reforged.retain(|r| r.0 != view);
            self.following.remove(&view);
            self.history.closed(view.0, now());
            self.logins.closed(view);
            if let Some(next) = tab.moving_to {
                self.engine.close_view(next.view);
            }
            self.engine.close_view(view);
        }
        self.forget_spent_burners();
        self.active = active.min(self.tabs.len() - 1);
        self.select(self.active);
        if self.tabs[self.active].url == pages::NEW_TAB_URL {
            self.focus_address();
        }
    }

    /// Saved tabs at the end of this window, in their trails and groups, each in its persona
    /// (one since deleted: the first), loading only once shown.
    pub(super) fn lazy_tabs(&mut self, saved: Vec<SavedTab>) {
        let mut made = Vec::new();
        let mut groups: HashMap<i64, u64> = HashMap::new();
        for saved in saved {
            let persona = self.known_persona(&saved.persona);
            let mut tab = self.make_tab("about:blank".into(), saved.title, persona);
            (tab.url, tab.lazy, tab.next_kind) = (saved.url, true, Some(Kind::Restored));
            tab.parent = saved.parent.and_then(|p| made.get(p).copied());
            tab.pinned = saved.pinned;
            tab.trail = saved.trail;
            tab.group = saved.group.map(|g| self.saved_group(&mut groups, &g));
            if saved.last_viewed > 0 {
                tab.viewed = saved.last_viewed;
            }
            tab.scroll = saved.scroll;
            tab.scroll_back = scroll_back(&tab.url, saved.scroll);
            made.push(tab.view);
            self.tabs.push(tab);
        }
    }

    /// Space `id` deleted: its tabs go to the shelf, under the space's name, never lost. Not
    /// the last space, nor one another window shows; this window's shows another space first.
    pub(super) fn delete_space(&mut self, id: i64) {
        let Some(space) = self.spaces.iter().find(|s| s.id == id).cloned() else {
            return;
        };
        if self.spaces.len() < 2 {
            return;
        }
        if self.space == Some(id) {
            let next = self.fresh_space(Some(id));
            self.switch_space(next);
            if self.space == Some(id) {
                return;
            }
        } else if self.shell_showing(id).is_some() {
            return;
        }
        if let Some(at) = self.parked.iter().position(|p| p.space == Some(id)) {
            let parked = self.parked.remove(at);
            let trail = format!("{} {}", space.symbol, space.name);
            for tab in parked.tabs {
                self.shelve_saved(tab, &trail);
            }
        }
        self.spaces.retain(|s| s.id != id);
        self.store.save_spaces(self.spaces.clone());
        self.changed();
    }

    /// A saved tab of a deleted space on the shelf, in a trail named `trail`: a web page only,
    /// as the shelf keeps.
    fn shelve_saved(&mut self, tab: SavedTab, trail: &str) {
        if !tab.url.starts_with("https://") && !tab.url.starts_with("http://") {
            return;
        }
        let id = self.shelf.iter().map(|s| s.item.id).max().unwrap_or(0) + 1;
        let item = ShelfItem {
            id,
            url: tab.url,
            title: tab.title,
            persona: tab.persona,
            trail: Some(trail.to_owned()),
            shelved_at: now(),
            scroll: tab.scroll,
        };
        self.store.save_shelf(ShelfWrite::Add(item.clone()));
        let (parent, view) = (None, None);
        self.shelf.push(Shelved { item, parent, view });
    }

    /// A space for a new window: the first no window shows with nothing in it, else a new one.
    /// Not `except`. Its parked entry, if any, is taken.
    pub(super) fn fresh_space(&mut self, except: Option<i64>) -> i64 {
        let idle = (self.spaces.iter().map(|s| s.id))
            .filter(|&id| Some(id) != except && self.shell_showing(id).is_none())
            .find(|&id| (self.parked.iter().find(|p| p.space == Some(id))).is_none_or(blank));
        match idle {
            Some(id) => {
                self.parked.retain(|p| p.space != Some(id));
                id
            }
            None => self.add_space("", "", "", None),
        }
    }

    /// Saved session `id`'s tabs as a new space named after it, shown in this window. The
    /// session stays.
    pub(super) fn session_as_space(&mut self, id: i64) {
        let Some(session) = self.sessions.iter().find(|s| s.id == id).cloned() else {
            return;
        };
        let space = self.add_space(&session.name, "", "", None);
        self.parked.push(Session {
            tabs: session.tabs,
            space: Some(space),
            parked: true,
            ..Session::default()
        });
        self.switch_space(space);
    }

    /// Parked spaces with no space known, or one a window shows, get a space of their own; a
    /// space's second parked set joins its first. Run once the windows are back at start.
    pub(super) fn settle_parked(&mut self) {
        let parked = std::mem::take(&mut self.parked);
        for mut session in parked {
            let known = (session.space)
                .filter(|&id| self.spaces.iter().any(|s| s.id == id))
                .filter(|&id| self.shell_showing(id).is_none());
            let id = match known {
                Some(id) => id,
                None => self.add_space("", "", "", None),
            };
            session.space = Some(id);
            match self.parked.iter_mut().find(|p| p.space == Some(id)) {
                Some(first) => first.tabs.extend(session.tabs),
                None => self.parked.push(session),
            }
        }
    }

    /// The spaces for the shell, in their order: which this window shows, and which another.
    pub(super) fn spaces_json(&self) -> Value {
        let spaces = self.spaces.iter().map(|s| {
            let here = self.space == Some(s.id);
            json!({
                "id": s.id,
                "name": s.name,
                "symbol": s.symbol,
                "colour": s.colour,
                "persona": s.persona,
                "current": here,
                "elsewhere": !here && self.shell_showing(s.id).is_some(),
            })
        });
        Value::Array(spaces.collect())
    }

    /// The shell's commands for spaces.
    pub(super) fn space_rpc(&mut self, command: &str, body: &Value) -> Option<Value> {
        let id = body["id"].as_i64();
        let text = |name: &str| body[name].as_str().unwrap_or_default().to_owned();
        let persona = body["persona"].as_str().map(str::to_owned);
        match command {
            "switchSpace" => self.switch_space(id?),
            "addSpace" => {
                let space =
                    self.add_space(&text("name"), &text("symbol"), &text("colour"), persona);
                self.switch_space(space);
            }
            "editSpace" => {
                let (name, symbol, colour) = (text("name"), text("symbol"), text("colour"));
                self.edit_space(id?, &name, &symbol, &colour, persona);
            }
            "moveSpace" => self.move_space(id?, body["step"].as_i64().unwrap_or(1)),
            "deleteSpace" => self.delete_space(id?),
            "sessionAsSpace" => self.session_as_space(id?),
            _ => return None,
        }
        self.changed();
        Some(json!({}))
    }
}
