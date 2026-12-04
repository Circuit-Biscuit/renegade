//! Triage without AI (docs/specs/tabs-and-omnibox.md, Triage): a short list of proposals for the
//! open tabs, each applied with one click by the browser, which keeps the undo. Only proposes:
//! this module looks at the tabs and says what could be done. With AI, tabs alike in meaning
//! share a topic (`renegade_ai::Index::topics`), and a topic's tabs are proposed as a group
//! ahead of the groups by place.

use std::collections::{BTreeMap, HashMap};

/// The triage sheet shows by itself from this many tabs.
pub const THRESHOLD: usize = 25;

/// A tab as triage sees it.
#[derive(Clone, Debug)]
pub struct Seen {
    pub view: u64,
    pub url: String,
    pub persona: String,
    /// When it was last viewed, in milliseconds since 1970.
    pub viewed: i64,
    pub pinned: bool,
    /// The tab showing now: never closed, shelved or saved by a proposal.
    pub active: bool,
    /// A burner's: never shelved or saved (nothing of a burner reaches the disk).
    pub burner: bool,
    /// The root of its trail (its own view when it is one).
    pub root: u64,
    /// The manual group it is in (D136).
    pub group: Option<u64>,
    /// The place it is at (renegade-nav's destination name), else its site.
    pub place: Option<String>,
    /// Its topic's number, with AI.
    pub topic: Option<usize>,
}

/// What triage proposes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Proposal {
    /// Close these tabs: each the same address, in the same persona, as a tab kept.
    Duplicates(Vec<u64>),
    /// Shelve these tabs, not viewed for `days`.
    Stale { views: Vec<u64>, days: u32 },
    /// Make these tabs of one place a group, named after the place.
    Group { place: String, views: Vec<u64> },
    /// Make these tabs of one topic a group: the topic's name, once the model has given it.
    Topic {
        name: Option<String>,
        views: Vec<u64>,
    },
    /// Save this trail, untouched for `days`, as a session and close it.
    Save {
        root: u64,
        name: String,
        count: usize,
        days: u32,
    },
}

impl Proposal {
    /// What the sheet says.
    pub fn text(&self) -> String {
        match self {
            Proposal::Duplicates(views) => {
                format!("Close {} duplicate{}", views.len(), plural(views.len()))
            }
            Proposal::Stale { views, days } => format!(
                "Shelve {} tab{} you haven't looked at in {}",
                views.len(),
                plural(views.len()),
                period(*days)
            ),
            Proposal::Group { place, views } => format!("Group {} tabs from {place}", views.len()),
            Proposal::Topic { name, views } => match name {
                Some(name) => format!("Group these {} tabs: {name}", views.len()),
                None => format!("Group these {} tabs on one topic", views.len()),
            },
            Proposal::Save { name, .. } => format!("Save '{name}' and close it"),
        }
    }

    /// The same proposal, as long as the tabs it is about are the same: what the sheet's
    /// button names.
    pub fn key(&self) -> String {
        match self {
            Proposal::Duplicates(_) => "duplicates".into(),
            Proposal::Stale { .. } => "stale".into(),
            Proposal::Group { place, .. } => format!("group:{place}"),
            Proposal::Topic { views, .. } => format!("topic:{}", views[0]),
            Proposal::Save { root, .. } => format!("save:{root}"),
        }
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn period(days: u32) -> String {
    match days {
        7 => "a week".into(),
        1 => "a day".into(),
        d => format!("{d} days"),
    }
}

const DAY_MS: i64 = 86_400_000;

/// The proposals for `tabs` (in order) at `now`. `stale_days` is the age a tab is proposed for
/// the shelf at, and `untouched_days` the age of a trail proposed for saving; `shelf_ok` is false
/// while the shelf keeps nothing (the history off). A group needs three tabs of one place, not
/// all in one trail already, and so does a topic, whose tabs are in no group by place; a trail
/// to save, two tabs or more. Topics come unnamed: the browser names them.
pub fn propose(
    tabs: &[Seen],
    now: i64,
    stale_days: u32,
    untouched_days: u32,
    shelf_ok: bool,
) -> Vec<Proposal> {
    let mut proposals = Vec::new();
    let movable = |t: &&Seen| !t.pinned && !t.active;
    // Duplicates: of each address in a persona, the tab viewed last stays.
    let mut by_address: HashMap<(&str, &str), Vec<&Seen>> = HashMap::new();
    for tab in tabs.iter().filter(|t| t.url.starts_with("http")) {
        let bare = tab.url.split('#').next().unwrap_or(&tab.url);
        by_address
            .entry((bare, &tab.persona))
            .or_default()
            .push(tab);
    }
    let mut duplicates: Vec<u64> = Vec::new();
    for same in by_address.values().filter(|same| same.len() > 1) {
        let keep = (same.iter())
            .max_by_key(|t| (t.active || t.pinned, t.viewed))
            .map(|t| t.view);
        duplicates.extend(
            same.iter()
                .filter(|t| movable(t))
                .map(|t| t.view)
                .filter(|&v| Some(v) != keep),
        );
    }
    duplicates.sort_unstable();
    if !duplicates.is_empty() {
        proposals.push(Proposal::Duplicates(duplicates.clone()));
    }
    let left = |t: &&Seen| !duplicates.contains(&t.view);
    // Stale: web pages not viewed for the days, for the shelf.
    let old = |t: &&Seen, days: u32| now - t.viewed > i64::from(days) * DAY_MS;
    if shelf_ok {
        let stale: Vec<u64> = (tabs.iter())
            .filter(movable)
            .filter(left)
            .filter(|t| !t.burner && t.url.starts_with("http") && old(t, stale_days))
            .map(|t| t.view)
            .collect();
        if !stale.is_empty() {
            proposals.push(Proposal::Stale {
                views: stale,
                days: stale_days,
            });
        }
    }
    // Groups: three tabs of one topic or place or more, in more than one trail or group.
    let spread = |same: &[&Seen]| {
        let mut roots: Vec<(Option<u64>, u64)> = (same.iter())
            .map(|t| (t.group, if t.group.is_some() { 0 } else { t.root }))
            .collect();
        roots.sort_unstable();
        roots.dedup();
        same.len() >= 3 && roots.len() > 1
    };
    let mut by_topic: BTreeMap<usize, Vec<&Seen>> = BTreeMap::new();
    for tab in tabs.iter().filter(|t| !t.pinned).filter(left) {
        if let Some(topic) = tab.topic {
            by_topic.entry(topic).or_default().push(tab);
        }
    }
    let mut grouped: Vec<u64> = Vec::new();
    for same in by_topic.into_values().filter(|same| spread(same)) {
        let views: Vec<u64> = same.iter().map(|t| t.view).collect();
        grouped.extend(&views);
        proposals.push(Proposal::Topic { name: None, views });
    }
    let mut by_place: BTreeMap<&str, Vec<&Seen>> = BTreeMap::new();
    for tab in
        (tabs.iter().filter(|t| !t.pinned).filter(left)).filter(|t| !grouped.contains(&t.view))
    {
        if let Some(place) = tab.place.as_deref() {
            by_place.entry(place).or_default().push(tab);
        }
    }
    for (place, same) in by_place {
        if spread(&same) {
            proposals.push(Proposal::Group {
                place: place.to_owned(),
                views: same.iter().map(|t| t.view).collect(),
            });
        }
    }
    // Trails untouched for days: to save and close. Not a burner's, nor the showing tab's.
    let mut trails: BTreeMap<u64, Vec<&Seen>> = BTreeMap::new();
    for tab in tabs.iter().filter(|t| !t.pinned) {
        trails.entry(tab.root).or_default().push(tab);
    }
    for (root, members) in trails {
        let untouched = members
            .iter()
            .all(|t| !t.active && !t.burner && old(t, untouched_days));
        if members.len() >= 2 && untouched {
            let name = members[0]
                .place
                .clone()
                .unwrap_or_else(|| members[0].url.clone());
            proposals.push(Proposal::Save {
                root,
                name,
                count: members.len(),
                days: untouched_days,
            });
        }
    }
    proposals
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000;

    fn tab(view: u64, url: &str, days_ago: i64, root: u64, place: &str) -> Seen {
        Seen {
            view,
            url: url.into(),
            persona: "tabs".into(),
            viewed: NOW - days_ago * DAY_MS - 1,
            pinned: false,
            active: false,
            burner: false,
            root,
            group: None,
            place: Some(place.into()),
            topic: None,
        }
    }

    /// The spec's acceptance fixture: 60 tabs with duplicates, stale tabs and one repository
    /// spread over several trails.
    fn sixty() -> Vec<Seen> {
        let mut tabs = Vec::new();
        for n in 0..60u64 {
            let (url, days, root, place) = match n {
                // Six tabs at three addresses: three duplicates.
                0..6 => (
                    format!("https://news.example/{}", n % 3),
                    0,
                    n,
                    "news.example".into(),
                ),
                // Twelve tabs of a week and more.
                6..18 => (
                    format!("https://old{n}.example/"),
                    9,
                    n,
                    format!("old{n}.example"),
                ),
                // Five pages of one repository, in four trails.
                18..23 => (
                    format!("https://git.example/me/diskvibe/{n}"),
                    1,
                    18 + (n % 4),
                    "me/diskvibe".into(),
                ),
                // A trail of three, untouched for four days.
                23..26 => (
                    format!("https://trip.example/{n}"),
                    4,
                    23,
                    "trip planning".into(),
                ),
                _ => (
                    format!("https://site{n}.example/"),
                    0,
                    n,
                    format!("site{n}.example"),
                ),
            };
            tabs.push(tab(n, &url, days, root, &place));
        }
        tabs[59].active = true;
        tabs
    }

    #[test]
    fn sixty_tabs_get_duplicates_stale_groups_and_a_trail_to_save() {
        let proposals = propose(&sixty(), NOW, 7, 3, true);
        let texts: Vec<String> = proposals.iter().map(Proposal::text).collect();
        assert_eq!(
            texts,
            [
                "Close 3 duplicates",
                "Shelve 12 tabs you haven't looked at in a week",
                "Group 5 tabs from me/diskvibe",
                // What is left of the news site once its duplicates go, in three trails.
                "Group 3 tabs from news.example",
                "Save 'trip planning' and close it",
            ]
        );
        // Of each address, the tab viewed last stays.
        let Proposal::Duplicates(closed) = &proposals[0] else {
            panic!("duplicates first");
        };
        assert_eq!(closed.len(), 3);
    }

    #[test]
    fn what_triage_never_touches() {
        let mut tabs = sixty();
        // Pinned, showing and burner tabs: never shelved or saved.
        for t in tabs.iter_mut().filter(|t| (6..18).contains(&t.view)) {
            t.burner = true;
        }
        tabs[23].pinned = true;
        tabs[24].active = true;
        tabs[59].active = false;
        let proposals = propose(&tabs, NOW, 7, 3, true);
        assert!(
            !proposals
                .iter()
                .any(|p| matches!(p, Proposal::Stale { .. }))
        );
        assert!(!proposals.iter().any(|p| matches!(p, Proposal::Save { .. })));
        // The history off: the shelf keeps nothing, so nothing is proposed for it.
        let proposals = propose(&sixty(), NOW, 7, 3, false);
        assert!(
            !proposals
                .iter()
                .any(|p| matches!(p, Proposal::Stale { .. }))
        );
        // A place already one trail is no group.
        let one: Vec<Seen> = (0..4)
            .map(|n| tab(n, "https://x.example/", 0, 0, "x"))
            .collect();
        let proposals = propose(&one, NOW, 7, 3, true);
        assert!(
            !proposals
                .iter()
                .any(|p| matches!(p, Proposal::Group { .. }))
        );
    }

    /// With AI: tabs of one topic, across sites and trails, are one group, ahead of the groups
    /// by place, and their tabs are in none of those.
    #[test]
    fn a_topic_groups_tabs_across_sites() {
        let mut tabs = sixty();
        // Three laptop-GPU pages on three sites, and two of the repository's pages.
        for (view, topic) in [(30, 0), (31, 0), (32, 0), (18, 0), (19, 0), (40, 1)] {
            tabs[view].topic = Some(topic);
        }
        let mut proposal = None;
        for p in propose(&tabs, NOW, 7, 3, true) {
            match p {
                Proposal::Topic { .. } => proposal = Some(p),
                Proposal::Group { place, views } if place == "me/diskvibe" => {
                    assert_eq!(
                        views,
                        [20, 21, 22],
                        "the topic's tabs are in no group by place"
                    );
                }
                _ => {}
            }
        }
        let Some(Proposal::Topic { name, views }) = proposal.clone() else {
            panic!("a topic is proposed");
        };
        assert_eq!((name, &views[..]), (None, &[18, 19, 30, 31, 32][..]));
        let proposal = proposal.unwrap();
        assert_eq!(proposal.text(), "Group these 5 tabs on one topic");
        assert_eq!(proposal.key(), "topic:18");
        let named = Proposal::Topic {
            name: Some("comparing laptop GPUs".into()),
            views,
        };
        assert_eq!(named.text(), "Group these 5 tabs: comparing laptop GPUs");
    }
}
