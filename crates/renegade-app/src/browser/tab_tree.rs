//! Moving tabs in the tree (docs/specs/tabs-and-omnibox.md, Structure: trails): a drag in the
//! sidebar or the strip, and the steps of the tab's menu and keys. The order and parents are
//! saved with the session like any other change to the tree. A moved tab joins the group of the
//! tab it is dropped at (D136), and leaves its own.

use super::{State, Tab};
use renegade_engine::{Engine, ViewId};
use serde_json::Value;

/// Where a moved tab goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum To {
    /// Before `target`, as its sibling.
    Before(ViewId),
    /// After `target` and the tabs under it, as its sibling.
    After(ViewId),
    /// Under `target`, after its other children.
    Into(ViewId),
    /// The end of the pinned row, or of the tabs as a trail of its own.
    End { pinned: bool },
}

impl To {
    /// The shell's `moveTab` body: `{ to, place: before | after | into }` or `{ end: pinned | tabs }`.
    pub(super) fn from_json(body: &Value) -> Option<Self> {
        match body["end"].as_str() {
            Some("pinned") => return Some(Self::End { pinned: true }),
            Some("tabs") => return Some(Self::End { pinned: false }),
            Some(_) => return None,
            None => {}
        }
        let target = ViewId(body["to"].as_u64()?);
        Some(match body["place"].as_str()? {
            "before" => Self::Before(target),
            "after" => Self::After(target),
            "into" => Self::Into(target),
            _ => return None,
        })
    }
}

/// A step of the tab's menu and keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// Before the sibling above it.
    Up,
    /// After the sibling below it.
    Down,
    /// Under the sibling above it.
    In,
    /// Out of its parent, right after it.
    Out,
}

impl Step {
    pub(super) fn from_json(body: &Value) -> Option<Self> {
        Some(match body["step"].as_str()? {
            "up" => Self::Up,
            "down" => Self::Down,
            "in" => Self::In,
            "out" => Self::Out,
            _ => return None,
        })
    }
}

impl<E: Engine> State<E> {
    /// Tab `view` moves, with the tabs under it. Into or next to a pinned tab, or to the end of
    /// the pinned row, it is pinned, alone (its children move up, as with the pin button); a
    /// pinned tab moved among the others is unpinned. Nothing moves into itself or under its own
    /// children, and a pinned tab takes no children (`Into` one is `After` it). False when
    /// nothing moved.
    pub(super) fn place_tab(&mut self, view: ViewId, to: To) -> bool {
        let index = |s: &Self, v: ViewId| s.tabs.iter().position(|t| t.view == v);
        let Some(at) = index(self, view) else {
            return false;
        };
        let target = match to {
            To::Before(t) | To::After(t) | To::Into(t) => Some(t),
            To::End { .. } => None,
        };
        let pinned = match target {
            Some(t) => {
                let Some(ti) = index(self, t) else {
                    return false;
                };
                if t == view || self.ancestors(ti).contains(&at) {
                    return false;
                }
                self.tabs[ti].pinned
            }
            None => matches!(to, To::End { pinned: true }),
        };
        let to = match to {
            To::Into(t) if pinned => To::After(t),
            to => to,
        };
        let showing = self.active_view();
        let mut block: Vec<Tab> = if pinned || self.tabs[at].pinned {
            let mut tab = self.tabs.remove(at);
            self.reparent(tab.view, tab.parent, tab.trail.take());
            vec![tab]
        } else {
            let end = self.child_slot(at);
            self.tabs.drain(at..end).collect()
        };
        let (slot, parent, group) = match to {
            To::End { pinned: true } => (
                self.tabs.iter().take_while(|t| t.pinned).count(),
                None,
                None,
            ),
            To::End { pinned: false } => (self.tabs.len(), None, None),
            To::Before(t) | To::After(t) | To::Into(t) => {
                // The target is not in the block: checked above.
                let ti = index(self, t).unwrap_or(0);
                let (parent, group) = (self.tabs[ti].parent, self.tabs[ti].group);
                match to {
                    To::Before(_) => (ti, parent, group),
                    To::After(_) => (self.child_slot(ti), parent, group),
                    _ => (self.child_slot(ti), Some(t), group),
                }
            }
        };
        block[0].parent = parent;
        block[0].pinned = pinned;
        for tab in &mut block {
            tab.group = group;
        }
        self.tabs.splice(slot..slot, block);
        self.active = (showing.and_then(|v| index(self, v))).unwrap_or(0);
        self.tidy_groups();
        true
    }

    /// Tab `index` takes a step among its siblings (the tabs with its parent, or the pinned
    /// row), or into or out of a trail. Nothing happens at an end.
    pub(super) fn step_tab(&mut self, index: usize, step: Step) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        let (view, parent, pinned) = (tab.view, tab.parent, tab.pinned);
        let siblings: Vec<ViewId> = (self.tabs.iter())
            .filter(|t| t.parent == parent && t.pinned == pinned)
            .map(|t| t.view)
            .collect();
        let at = siblings.iter().position(|&v| v == view).unwrap_or(0);
        let above = at.checked_sub(1).map(|i| siblings[i]);
        let to = match step {
            Step::Up => above.map(To::Before),
            Step::Down => siblings.get(at + 1).copied().map(To::After),
            Step::In if !pinned => above.map(To::Into),
            Step::In => None,
            Step::Out => parent.map(To::After),
        };
        if let Some(to) = to {
            self.place_tab(view, to);
        }
    }
}
