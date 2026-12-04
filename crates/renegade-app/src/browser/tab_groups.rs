//! Manual tab groups (docs/specs/tabs-and-omnibox.md, Structure: trails; D136): tabs the user
//! picked, together under a name and a colour, above the trails. A group's tabs follow one
//! another in `State::tabs`; pinned tabs are in none. Saved with the session (burners' tabs
//! never are).

use super::{State, Tab};
use renegade_engine::{Engine, ViewId};
use std::collections::HashSet;

/// The colours a group can take, by the name the shell styles them with (D159): ten hues and two
/// neutrals, in the order new groups take them, neighbours far apart.
pub(super) const COLOURS: [&str; 12] = [
    "orange", "blue", "green", "purple", "yellow", "teal", "pink", "red", "indigo", "coral",
    "grey", "light",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Group {
    pub(super) id: u64,
    pub(super) name: String,
    pub(super) colour: &'static str,
    /// Folded to its chip or line (D164): only its showing tab, if any, still shows.
    pub(super) folded: bool,
}

/// `name` as the shell sent it: one line, at most 80 characters.
pub(super) fn clean_name(name: &str) -> String {
    name.trim().chars().take(80).collect()
}

/// One of [`COLOURS`], if `name` is.
pub(super) fn colour(name: &str) -> Option<&'static str> {
    COLOURS.iter().copied().find(|&c| c == name)
}

impl<E: Engine> State<E> {
    /// A new group of `views` (the tabs under each come along), where the first of them was;
    /// named `name`, else after the first tab's trail. A tab whose parent stays behind starts a
    /// trail of its own in the group. Pinned tabs are left out. Its id, or none when no tab could
    /// be grouped.
    pub(super) fn group_tabs(&mut self, views: &[ViewId], name: Option<String>) -> Option<u64> {
        let chosen: Vec<usize> = (0..self.tabs.len())
            .filter(|&i| !self.tabs[i].pinned && views.contains(&self.tabs[i].view))
            .collect();
        let tops: Vec<usize> = (chosen.iter().copied())
            .filter(|&i| !self.ancestors(i).iter().any(|a| chosen.contains(a)))
            .collect();
        let first = *tops.first()?;
        let mut moved = vec![false; self.tabs.len()];
        for &top in &tops {
            moved[top..self.child_slot(top)].fill(true);
        }
        let name = name
            .map(|n| clean_name(&n))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| clean_name(&self.trail_name(self.root(first))));
        let used: Vec<&str> = self.groups.iter().map(|g| g.colour).collect();
        let colour = (COLOURS.iter().copied())
            .find(|c| !used.contains(c))
            .unwrap_or(COLOURS[self.groups.len() % COLOURS.len()]);
        self.next_group += 1;
        let id = self.next_group;

        let showing = self.active_view();
        let moved_views: HashSet<ViewId> = (self.tabs.iter().zip(&moved))
            .filter(|(_, m)| **m)
            .map(|(t, _)| t.view)
            .collect();
        let mut slot = moved[..first].iter().filter(|&&m| !m).count();
        let (mut block, mut rest): (Vec<Tab>, Vec<Tab>) = (std::mem::take(&mut self.tabs)
            .into_iter())
        .partition(|t| moved_views.contains(&t.view));
        for tab in &mut block {
            if tab.parent.is_some_and(|p| !moved_views.contains(&p)) {
                tab.parent = None;
            }
            tab.group = Some(id);
        }
        // Not in the middle of a trail, nor of another group: after them.
        while slot < rest.len()
            && (rest[slot].parent.is_some()
                || (slot > 0
                    && rest[slot].group.is_some()
                    && rest[slot].group == rest[slot - 1].group))
        {
            slot += 1;
        }
        rest.splice(slot..slot, block);
        self.tabs = rest;
        self.groups.push(Group {
            id,
            name,
            colour,
            folded: false,
        });
        self.active =
            (showing.and_then(|v| self.tabs.iter().position(|t| t.view == v))).unwrap_or(0);
        self.tidy_groups();
        Some(id)
    }

    /// Group `id` is gone; its tabs stay where they are.
    pub(super) fn ungroup(&mut self, id: u64) {
        for tab in self.tabs.iter_mut().filter(|t| t.group == Some(id)) {
            tab.group = None;
        }
        self.groups.retain(|g| g.id != id);
    }

    /// Keeps the groups whole after the tree changed: pinned tabs are in no group; a tab opened
    /// from a grouped tab, right after its group, joins it; a group's tabs are one run (a tab
    /// cut off from its group's first run leaves it); a group with no tabs is gone.
    // ponytail: O(n²) through `parent_index`, a millisecond at a few hundred tabs.
    pub(super) fn tidy_groups(&mut self) {
        let mut ended: HashSet<u64> = HashSet::new();
        let mut previous: Option<u64> = None;
        for i in 0..self.tabs.len() {
            let parents = self.parent_index(i).map(|p| self.tabs[p].group);
            let tab = &mut self.tabs[i];
            if tab.pinned {
                tab.group = None;
            } else if tab.group.is_none() && previous.is_some() && parents == Some(previous) {
                tab.group = previous;
            }
            if tab.group.is_some_and(|g| ended.contains(&g)) {
                tab.group = None;
            }
            if previous != tab.group {
                ended.extend(previous);
            }
            previous = tab.group;
        }
        let tabs = &self.tabs;
        self.groups
            .retain(|g| tabs.iter().any(|t| t.group == Some(g.id)));
    }
}
