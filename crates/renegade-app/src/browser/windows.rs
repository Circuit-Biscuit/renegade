//! Several windows (D140, docs/specs/tabs-and-omnibox.md, Windows). Each window has its own
//! tabs, trails, groups, pinned tabs, showing tab, split, peek, address bar list and full screen; the
//! rest of [`State`] (personas, Shield, the shelf, sessions, history, settings) is shared.
//!
//! The window being handled has its part in `State`'s own fields, so the rest of the browser
//! works on "the tabs" as it did with one window. The other windows wait in `State::others`, and
//! trade places with it ([`State::enter`]) for an event, a key or a request of theirs; once that
//! is handled, the window the user is in comes back ([`State::go_home`]). D141.

use super::{Duplicate, Peek, State, Tab, Undo, now, tab_groups::Group};
use crate::{omnibox::Omnibox, pages};
use renegade_engine::{Engine, Rect, ViewId, WindowBounds};
use renegade_store::{CLOSED_WINDOWS, ClosedWindow, Session};
use std::mem::{swap, take};

/// How far below and right of the window it came from a new window opens, in DIP.
const CASCADE: i32 = 32;
/// Where a window made by dropping a tab outside goes: its top left this far up and left of the
/// pointer, in DIP, so the pointer lands about on the sidebar's first rows. ponytail: fixed; take
/// the dragged row's place in its window if the jump shows.
const GRAB: i32 = 48;

/// A window's own part of the state, while another window is handled.
#[derive(Default)]
pub(super) struct Win {
    shell: Option<ViewId>,
    shell_ready: bool,
    pushed: String,
    tabs: Vec<Tab>,
    active: usize,
    content: Rect,
    window: Option<WindowBounds>,
    window_fullscreen: bool,
    page_fullscreen: Option<ViewId>,
    split: Option<(ViewId, ViewId)>,
    peek: Option<Box<Peek>>,
    duplicate: Option<Duplicate>,
    omnibox: Omnibox,
    panel: super::panel::Panel,
    triage_asked: bool,
    triage_undo: Option<(String, Undo)>,
    groups: Vec<Group>,
    strip: bool,
    sidebar_width: Option<i32>,
    closing_window: Option<Session>,
    space: Option<i64>,
}

/// Whether a window with these parts holds `view`: its shell, its list, a tab, a tab's
/// replacement or its peek.
fn holds(
    shell: Option<ViewId>,
    tabs: &[Tab],
    peek: Option<&Peek>,
    omnibox: &Omnibox,
    view: ViewId,
) -> bool {
    shell == Some(view)
        || omnibox.popup == Some(view)
        || peek.is_some_and(|p| p.tab.view == view)
        || tabs
            .iter()
            .any(|t| t.view == view || t.moving_to.as_ref().is_some_and(|next| next.view == view))
}

impl<E: Engine> State<E> {
    /// Trades the window handled now for `w`.
    fn swap_win(&mut self, w: &mut Win) {
        swap(&mut self.shell, &mut w.shell);
        swap(&mut self.shell_ready, &mut w.shell_ready);
        swap(&mut self.pushed, &mut w.pushed);
        swap(&mut self.tabs, &mut w.tabs);
        swap(&mut self.active, &mut w.active);
        swap(&mut self.content, &mut w.content);
        swap(&mut self.window, &mut w.window);
        swap(&mut self.window_fullscreen, &mut w.window_fullscreen);
        swap(&mut self.page_fullscreen, &mut w.page_fullscreen);
        swap(&mut self.split, &mut w.split);
        swap(&mut self.peek, &mut w.peek);
        swap(&mut self.duplicate, &mut w.duplicate);
        swap(&mut self.omnibox, &mut w.omnibox);
        swap(&mut self.panel, &mut w.panel);
        swap(&mut self.triage_asked, &mut w.triage_asked);
        swap(&mut self.triage_undo, &mut w.triage_undo);
        swap(&mut self.groups, &mut w.groups);
        swap(&mut self.strip, &mut w.strip);
        swap(&mut self.sidebar_width, &mut w.sidebar_width);
        swap(&mut self.closing_window, &mut w.closing_window);
        swap(&mut self.space, &mut w.space);
    }

    /// Makes window `shell` the one handled; nothing if there is no such window.
    pub(super) fn enter(&mut self, shell: ViewId) {
        if self.shell == Some(shell) {
            return;
        }
        if let Some(i) = self.others.iter().position(|w| w.shell == Some(shell)) {
            let mut w = take(&mut self.others[i]);
            self.swap_win(&mut w);
            self.others[i] = w;
        }
    }

    /// Makes the window of `view` (a shell, a tab, a list) the one handled.
    pub(super) fn visit(&mut self, view: ViewId) {
        if let Some(shell) = self.window_of(view) {
            self.enter(shell);
        }
    }

    /// Back to the window the user is in.
    pub(super) fn go_home(&mut self) {
        if let Some(home) = self.home {
            self.enter(home);
        }
    }

    /// The window (its shell) that holds `view`.
    pub(super) fn window_of(&self, view: ViewId) -> Option<ViewId> {
        let here = (self.shell, &self.tabs, self.peek.as_deref(), &self.omnibox);
        let others = self.others.iter();
        let mut all = std::iter::once(here)
            .chain(others.map(|w| (w.shell, &w.tabs, w.peek.as_deref(), &w.omnibox)));
        all.find(|(shell, tabs, peek, omnibox)| holds(*shell, tabs, *peek, omnibox, view))
            .and_then(|(shell, ..)| shell)
    }

    /// Runs `f` in every window, this one first; this one is handled again afterwards. `f` must
    /// not open or close windows.
    pub(super) fn each_window(&mut self, mut f: impl FnMut(&mut Self)) {
        f(self);
        for i in 0..self.others.len() {
            let mut w = take(&mut self.others[i]);
            self.swap_win(&mut w);
            f(self);
            self.swap_win(&mut w);
            self.others[i] = w;
        }
    }

    /// The tabs of every window.
    pub(super) fn all_tabs(&self) -> impl Iterator<Item = &Tab> {
        let others = self.others.iter().flat_map(|w| &w.tabs);
        self.tabs.iter().chain(others)
    }

    /// The tabs of every window, to change.
    pub(super) fn all_tabs_mut(&mut self) -> impl Iterator<Item = &mut Tab> {
        let others = self.others.iter_mut().flat_map(|w| &mut w.tabs);
        self.tabs.iter_mut().chain(others)
    }

    /// The other windows, by shell, each with its showing tab: "Move tab to window ›".
    pub(super) fn other_windows(&self) -> Vec<(ViewId, Option<&Tab>)> {
        let mut windows: Vec<(ViewId, Option<&Tab>)> = (self.others.iter())
            .filter_map(|w| Some((w.shell?, w.tabs.get(w.active))))
            .collect();
        windows.sort_by_key(|(shell, _)| *shell);
        windows
    }

    /// Opens a window at `bounds`, the window handled from now on and the user's: no tabs yet,
    /// its tabs where Settings › Tabs puts them in new windows, its sidebar as wide as by default.
    pub(super) fn open_window(&mut self, bounds: Option<WindowBounds>) {
        if self.shell.is_some() {
            let mut w = Win::default();
            self.swap_win(&mut w);
            self.others.push(w);
        }
        self.window = bounds;
        self.strip = self.strip_default;
        self.sidebar_width = None;
        self.space = None;
        let shell = self.engine.open_window(pages::SHELL_URL, bounds);
        self.shell = Some(shell);
        self.home = Some(shell);
    }

    /// Where a window opened from this one goes: a little below and right of it.
    fn next_bounds(&self) -> Option<WindowBounds> {
        self.window.map(|b| WindowBounds {
            x: b.x + CASCADE,
            y: b.y + CASCADE,
            ..b
        })
    }

    /// The window (its shell) that shows space `id` (D171).
    pub(super) fn shell_showing(&self, id: i64) -> Option<ViewId> {
        if self.space == Some(id) {
            return self.shell;
        }
        (self.others.iter())
            .find(|w| w.space == Some(id))
            .and_then(|w| w.shell)
    }

    /// This window keeps the space it says, if that is known and shown nowhere else and parked
    /// nowhere; else it shows a space of its own (D171).
    pub(super) fn ensure_space(&mut self) {
        let mine = self.space.filter(|&id| {
            self.spaces.iter().any(|s| s.id == id)
                && !self.others.iter().any(|w| w.space == Some(id))
                && !self.parked.iter().any(|p| p.space == Some(id))
        });
        if mine.is_none() {
            self.space = None;
            self.space = Some(self.fresh_space(None));
        }
    }

    /// Ctrl+N: a window with a new tab, in a space of its own (an empty one no window shows,
    /// else a new one, D171), as the space's persona, else the persona of the tab that showed.
    pub(super) fn new_window(&mut self) {
        let shown = self.current_persona();
        self.open_window(self.next_bounds());
        self.space = Some(self.fresh_space(None));
        let persona = self.space_default_persona().unwrap_or(shown);
        self.add_titled_tab(pages::NEW_TAB_URL.into(), String::new(), persona);
        self.select(0);
        self.focus_address();
    }

    /// Tab `index` goes, as it is, to window `to`, or to a new window (`None`): no reload, the
    /// same persona and back list (D140). It leaves its trail (its children move up, as when it
    /// closes) and its group, and shows in front in the other window. A window left with no tab closes.
    pub(super) fn move_to_window(&mut self, index: usize, to: Option<ViewId>) {
        self.move_into(index, to, self.next_bounds());
    }

    /// Tab `index` dragged out of its window and dropped at screen point (`x`, `y`), in DIP
    /// (D143): into the Renegade window there, or else a new window there, the size of this one.
    /// A drop on its own window (its edge) changes nothing.
    pub(super) fn drop_outside(&mut self, index: usize, x: i32, y: i32) {
        match self.engine.window_at(x, y) {
            Some(to) if Some(to) == self.shell => {}
            Some(to) => self.move_to_window(index, Some(to)),
            None => {
                let bounds = self.window.map(|b| WindowBounds {
                    x: x - GRAB,
                    y: y - GRAB,
                    maximized: false,
                    ..b
                });
                self.move_into(index, None, bounds);
            }
        }
    }

    /// [`move_to_window`](Self::move_to_window), with a new window at `bounds`.
    fn move_into(&mut self, index: usize, to: Option<ViewId>, bounds: Option<WindowBounds>) {
        let known = to.is_none_or(|to| self.others.iter().any(|w| w.shell == Some(to)));
        if self.tabs.get(index).is_none() || !known || self.peek.is_some() {
            return;
        }
        let tab = self.detach(index);
        let view = tab.view;
        match to {
            Some(to) => self.enter(to),
            None => {
                self.open_window(bounds);
                self.space = Some(self.fresh_space(None));
            }
        }
        let Some(shell) = self.shell else {
            return;
        };
        self.engine.move_view(view, shell);
        let at = match tab.pinned {
            true => self.tabs.iter().take_while(|t| t.pinned).count(),
            false => self.tabs.len(),
        };
        self.insert_tab(at, tab);
        self.engine.set_bounds(view, self.bounds_of(view));
        self.select(at);
        self.home = Some(shell);
        if to.is_some() {
            self.engine.activate_window(shell);
        }
    }

    /// This window, not the last, begins to close (D167): kept as it is now, its tabs and
    /// groups, its layout and place. A second try after a page cancelled the close keeps what
    /// the first kept.
    pub(super) fn window_closing(&mut self) {
        if self.closing_window.is_none() {
            self.closing_window = Some(self.window_session());
        }
    }

    /// Window `shell` has closed (the engine closes a window with its last tab): its part goes,
    /// into the recently closed if it was closing as one of several (D167). The last window's
    /// stays, for the session saved as Renegade quits.
    pub(super) fn window_closed(&mut self, shell: ViewId) {
        self.enter(shell);
        let session = self.closing_window.take();
        let kept = (session.clone()).filter(|s| !s.tabs.is_empty() && !self.history_off);
        if let Some(session) = kept {
            let closed = ClosedWindow {
                closed_at: now(),
                session,
            };
            self.store.add_closed_window(closed.clone());
            self.closed_windows.insert(0, closed);
            self.closed_windows.truncate(CLOSED_WINDOWS);
        }
        // Its space stays, with its tabs, parked (D171).
        if let Some(session) = session.filter(|s| s.space.is_some()) {
            self.parked.retain(|p| p.space != session.space);
            self.parked.push(Session {
                window: None,
                parked: true,
                ..session
            });
            self.space = None;
        }
        if self.shell == Some(shell) {
            if let Some(mut w) = self.others.pop() {
                self.swap_win(&mut w);
            }
        } else {
            self.others.retain(|w| w.shell != Some(shell));
        }
        if self.home == Some(shell) {
            self.home = self.shell;
        }
    }

    /// Closed window `closed_at` opens again where it was, on its monitor if that is still
    /// there (D165), with its tabs, groups and layout, in front. Its space, if it is still
    /// parked, comes back as it is now (D171); if another window shows it, that one comes to
    /// the front.
    pub(super) fn reopen_window(&mut self, closed_at: i64) {
        let Some(at) = self
            .closed_windows
            .iter()
            .position(|c| c.closed_at == closed_at)
        else {
            return;
        };
        let mut closed = self.closed_windows.remove(at);
        self.store.remove_closed_window(closed_at);
        if let Some(id) = closed.session.space {
            if let Some(shell) = self.shell_showing(id) {
                self.engine.activate_window(shell);
                return;
            }
            if let Some(i) = self.parked.iter().position(|p| p.space == Some(id)) {
                let parked = self.parked.remove(i);
                closed.session = Session {
                    window: closed.session.window,
                    parked: false,
                    ..parked
                };
            }
        }
        let (active, persona) = self.restore_window(closed.session);
        self.show_first(active, persona);
        if let Some(shell) = self.shell {
            self.engine.activate_window(shell);
        }
    }

    /// The closed windows for the shell and the new tab page, newest first: each with its tab
    /// count and the tab that showed in it.
    pub(super) fn closed_windows_json(&self) -> Vec<serde_json::Value> {
        (self.closed_windows.iter())
            .map(|c| {
                let tabs = &c.session.tabs;
                let shown = tabs.get(c.session.active).or(tabs.first());
                let (title, url) = shown.map_or(("", ""), |t| (&t.title, &t.url));
                serde_json::json!({ "closedAt": c.closed_at, "tabs": tabs.len(), "title": title, "url": url })
            })
            .collect()
    }

    /// Ctrl+Shift+T (D167): what closed last opens again, the tab on the shelf or the window.
    pub(super) fn reopen_closed(&mut self) {
        let tab = self.shelf.last().map(|s| (s.item.shelved_at, s.item.id));
        let window = self.closed_windows.first().map(|c| c.closed_at);
        match (tab, window) {
            (Some((tab_at, _)), Some(window_at)) if window_at >= tab_at => {
                self.reopen_window(window_at);
            }
            (Some((_, id)), _) => self.unshelve(id),
            (None, Some(window_at)) => self.reopen_window(window_at),
            (None, None) => {}
        }
    }

    /// The session to save: every window, in the order they were opened, each with its bounds
    /// and its tabs, but no burner's tab and no welcome page. A window left with nothing to save
    /// is not saved, unless no window has anything.
    pub(super) fn session(&mut self) -> Vec<Session> {
        let mut windows: Vec<(ViewId, Session)> = Vec::new();
        self.each_window(|s| {
            if let Some(shell) = s.shell {
                windows.push((shell, s.window_session()));
            }
        });
        windows.sort_by_key(|(shell, _)| *shell);
        let mut windows: Vec<Session> = windows.into_iter().map(|(_, w)| w).collect();
        match windows.iter().any(|w| !w.tabs.is_empty()) {
            true => windows.retain(|w| !w.tabs.is_empty()),
            false => windows.truncate(1),
        }
        // The parked spaces after the windows (D171).
        windows.extend(self.parked.iter().cloned());
        windows
    }
}
