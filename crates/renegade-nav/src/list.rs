//! The address bar's list (docs/specs/tabs-and-omnibox.md, The list): what the ranking found,
//! composed into rows.
//!
//! 1. The best destination. A destination that is a habit in more than one persona has a row for
//!    each, most visited first (the spec's Accounts).
//! 2. More destinations by score, at most two a site unless the input names that site.
//!
//! Open tabs are not listed: "Switch to tab" was removed at the owner's request (D91).
//!
//! ponytail: shelved tabs, bookmarks, sessions, commands and search suggestions join as their
//! features come (M4's later tasks; commands and suggestions with the list's second part).

use crate::{
    History, Page,
    rank::{bare, fold},
};
use std::collections::HashMap;

/// More destinations than rows are ranked, so that the cap of two a site still fills the list.
const CANDIDATES: usize = 3;

/// At most this many rows of one site, after the first, unless the input names it.
const PER_SITE: usize = 2;

/// A row of the list: a destination, where picking it goes, and its title. `persona` when it is
/// one of the destination's rows per persona: it opens in that persona.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub destination: usize,
    pub url: String,
    pub title: String,
    pub persona: Option<String>,
}

/// The list for an input.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct List {
    pub items: Vec<Item>,
    /// What the address bar may add after the input (inline completion): row one's prefix past
    /// what was typed, when the ranking allows it.
    pub inline: Option<String>,
}

impl History {
    /// The list for `input`, `rows` long at most.
    pub fn list(&self, input: &str, now: i64, rows: usize) -> List {
        let ranked = self.rank(input, now, rows.saturating_mul(CANDIDATES));
        let typed = fold(input.trim());
        let bare = bare(&typed).split_whitespace().next().unwrap_or_default();
        let mut list = List {
            inline: ranked.first().and_then(|row| {
                let prefix = &self.destinations[row.destination].prefix;
                row.inline.as_ref()?;
                prefix.get(bare.len()..).map(str::to_owned)
            }),
            ..List::default()
        };
        let mut per_site: HashMap<&str, usize> = HashMap::new();
        for row in &ranked {
            if list.items.len() == rows {
                break;
            }
            let destination = &self.destinations[row.destination];
            let site = destination.site.as_str();
            let shown = per_site.entry(site).or_default();
            let named = !bare.is_empty()
                && (site.starts_with(bare) || destination.prefix.starts_with(bare));
            if !list.items.is_empty() && *shown >= PER_SITE && !named {
                continue;
            }
            *shown += 1;
            let (url, title) = self.home(row.destination);
            let personas = self.habitual_in(row.destination);
            if personas.len() < 2 {
                list.items.push(Item {
                    destination: row.destination,
                    url,
                    title,
                    persona: None,
                });
                continue;
            }
            for persona in personas.into_iter().take(rows - list.items.len()) {
                list.items.push(Item {
                    destination: row.destination,
                    url: url.clone(),
                    title: title.clone(),
                    persona: Some(persona.to_owned()),
                });
            }
        }
        list
    }

    /// The new tab page's "Frequent" (D157): the `limit` places with the most habit at `now`,
    /// best first, each as [`home`](Self::home) opens it. Places forgotten, expired or never
    /// suggested are left out, as in the address bar.
    pub fn frequent(&self, now: i64, limit: usize) -> Vec<(String, String)> {
        let mut found: Vec<(usize, f64)> = (self.destinations.iter().enumerate())
            .filter(|(_, d)| d.visits > 0 && !self.never.contains(&d.site))
            .map(|(index, d)| (index, d.habit(now)))
            .collect();
        found.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        found.truncate(limit);
        found
            .into_iter()
            .map(|(index, _)| self.home(index))
            .collect()
    }

    /// The new tab page's "Recent" (D157): the `limit` pages visited last, newest first. Pages
    /// forgotten or expired, and never-suggested sites, are left out.
    pub fn recent(&self, limit: usize) -> Vec<&Page> {
        let mut kept: Vec<usize> = (self.by_url.values().copied())
            .filter(|&page| {
                !self
                    .never
                    .contains(&self.destinations[self.pages[page].destination].site)
            })
            .collect();
        kept.sort_by_key(|&page| std::cmp::Reverse((self.last[page], page)));
        kept.truncate(limit);
        kept.into_iter().map(|page| &self.pages[page]).collect()
    }

    /// Where picking destination `index` goes, and its title: its own page (the prefix itself,
    /// as visited), or else its prefix reached as the page visited last was (scheme, `www.`),
    /// titled with its name.
    pub fn home(&self, index: usize) -> (String, String) {
        let destination = &self.destinations[index];
        let slash = if destination.prefix.contains('/') {
            ""
        } else {
            "/"
        };
        for scheme in ["https://", "http://"] {
            for www in ["", "www."] {
                let url = format!("{scheme}{www}{}{slash}", destination.prefix);
                if let Some(&page) = self.by_url.get(&url) {
                    let title = &self.pages[page].title;
                    let title = if title.is_empty() {
                        &destination.name
                    } else {
                        title
                    };
                    return (url, title.clone());
                }
            }
        }
        // As the page visited last was reached: its scheme, and `www.` if it had it.
        let latest = self
            .pages
            .get(self.latest[index])
            .map_or("https://", |p| p.url.as_str());
        let (scheme, rest) = latest.split_once("://").unwrap_or(("https", ""));
        let www = if rest.starts_with("www.") { "www." } else { "" };
        let url = format!("{scheme}://{www}{}{slash}", destination.prefix);
        (url, destination.name.clone())
    }
}
