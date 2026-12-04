//! Ranking (docs/specs/tabs-and-omnibox.md, Score): habit decides the order; the text match only
//! decides who is eligible.
//!
//! ```text
//! score(input, d) = eligible(input, d) × (habit(d) + learned(input, d)) × match_bonus(input, d)
//! ```
//!
//! Everything is compared lower case and without accents ([`fold`]). Each destination keeps one
//! text to be found by (its name, prefix, pages' addresses and titles), so ranking reads no visits
//! and builds nothing while the user types.

use crate::{History, fade};
use icu_normalizer::DecomposingNormalizerBorrowed;
use memchr::memmem::{self, Finder};
use renegade_store::{DemoteRow, HistoryWrite, PickRow};
use std::collections::HashSet;

/// Learned picks weigh this much against habit.
const LEARNED_WEIGHT: f64 = 4.0;

/// A pick's half-life, in days.
const PICK_HALF_LIFE_DAYS: f64 = 90.0;

/// Passed over this often for one input, row one is demoted for it.
const DEMOTE_AFTER: u32 = 3;

/// A row of the address bar's list: a destination, best first.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// An index into [`History::destinations`].
    pub destination: usize,
    pub score: f64,
    /// What the address bar may complete the input to: the destination's prefix, in row one only,
    /// and only for a destination with real habit (two counted visits) or a learned pick. A
    /// one-off is never completed.
    pub inline: Option<String>,
}

/// A destination picked after typing `prefix` (folded), its score as it stood at `ts`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pick {
    pub prefix: String,
    pub destination: usize,
    pub score: f64,
    pub ts: i64,
}

/// Lower case, without accents: what is compared.
pub(crate) fn fold(text: &str) -> String {
    let nfd = DecomposingNormalizerBorrowed::new_nfd();
    nfd.normalize_iter(text.chars())
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .flat_map(char::to_lowercase)
        .collect()
}

/// A new destination's text: its name, then its prefix, a line each (bonus reads them there).
pub(crate) fn text(name: &str, prefix: &str) -> String {
    format!("{}\n{}", fold(name), fold(prefix))
}

/// A page joins its destination's text: its address without the scheme, and its title.
pub(crate) fn add_page(text: &mut String, url: &str, title: &str) {
    let url = url.split_once("://").map_or(url, |(_, rest)| rest);
    text.push('\n');
    text.push_str(&fold(url));
    add_title(text, title);
}

/// A title joins its destination's text, unless it is there already.
pub(crate) fn add_title(text: &mut String, title: &str) {
    let title = fold(title);
    if !title.is_empty() && !text.contains(&title) {
        text.push('\n');
        text.push_str(&title);
    }
}

/// The input without `http://`, `https://` or `www.` at its start: what a destination's text and
/// prefix are compared with.
pub(crate) fn bare(input: &str) -> &str {
    let input = input.strip_prefix("https://").unwrap_or(input);
    let input = input.strip_prefix("http://").unwrap_or(input);
    input.strip_prefix("www.").unwrap_or(input)
}

/// Whether `word` starts a destination's host (without `www.`) or its name.
fn names(text: &str, word: &str) -> bool {
    let mut lines = text.split('\n');
    let name = lines.next().unwrap_or_default();
    let host = lines.next().unwrap_or_default().split('/').next();
    let bare = word.strip_prefix("www.").unwrap_or(word);
    host.unwrap_or_default().starts_with(bare) || name.starts_with(bare)
}

/// Where `word` matches in a destination's `text`: 2.0 at the start of its host (without `www.`)
/// or of its name, 1.5 at the start of a word anywhere, 1.0 inside a word. Bounded by 2, so a
/// perfect match on a place visited once never beats a looser one on a place visited daily.
fn bonus(text: &str, word: &str) -> f64 {
    if names(text, word) {
        return 2.0;
    }
    let word_start = memmem::find_iter(text.as_bytes(), word).any(|at| {
        let before = text[..at].chars().next_back();
        before.is_none_or(|c| !c.is_alphanumeric())
    });
    if word_start { 1.5 } else { 1.0 }
}

impl History {
    /// The `limit` destinations `input` most likely means, best first. Every word of the input
    /// must be in the destination's text. A habitual destination (two counted visits or a learned
    /// pick) whose host or name starts with the input goes before the others, however much more
    /// they are used: "play" means play.google.com, not a busy site with "play" somewhere in a
    /// page's title or address. A destination passed over three times for this input (or one it
    /// starts with) goes after all others. ponytail: the match bonus is the first
    /// word's; the list's composition (two rows a site, tabs, bookmarks) is the address bar's.
    pub fn rank(&self, input: &str, now: i64, limit: usize) -> Vec<Row> {
        let typed = fold(input.trim());
        let words: Vec<&str> = bare(&typed).split_whitespace().collect();
        let Some(first) = words.first() else {
            return Vec::new();
        };
        let mut learned = vec![0.0; self.destinations.len()];
        for pick in &self.picks {
            if typed.starts_with(&pick.prefix) || pick.prefix.starts_with(&typed) {
                learned[pick.destination] += pick.score * fade(now - pick.ts, PICK_HALF_LIFE_DAYS);
            }
        }
        let demoted: HashSet<usize> = self
            .demotes
            .iter()
            .filter(|((prefix, _), n)| **n >= DEMOTE_AFTER && typed.starts_with(prefix.as_str()))
            .map(|((_, destination), _)| *destination)
            .collect();
        let finders: Vec<Finder> = words.iter().map(Finder::new).collect();
        // (demoted, not named by the input, row): sorted in that order, then by score.
        let mut rows: Vec<(bool, bool, Row)> = Vec::new();
        for (index, (destination, text)) in self.destinations.iter().zip(&self.texts).enumerate() {
            // A place forgotten or expired stays in memory, with no visits: it is not listed. Nor is
            // one whose visits so far counted for nothing (a tab open there shows as a tab row).
            if destination.visits == 0 && learned[index] == 0.0 {
                continue;
            }
            // Never suggested, as the user asked ("Never suggest this site").
            if self.never.contains(&destination.site) {
                continue;
            }
            if !finders.iter().all(|f| f.find(text.as_bytes()).is_some()) {
                continue;
            }
            let habit = destination.habit(now) + LEARNED_WEIGHT * learned[index];
            let row = Row {
                destination: index,
                score: habit * bonus(text, first),
                inline: None,
            };
            let habitual = destination.visits >= 2 || learned[index] > 0.0;
            let named = habitual && names(text, first);
            rows.push((demoted.contains(&index), !named, row));
        }
        type Ranked = (bool, bool, Row);
        let order = |(a_demoted, a_loose, a): &Ranked, (b_demoted, b_loose, b): &Ranked| {
            let order = a_demoted.cmp(b_demoted).then(a_loose.cmp(b_loose));
            let order = order.then(b.score.total_cmp(&a.score));
            order.then(a.destination.cmp(&b.destination))
        };
        // The best `limit` only: sorting thousands of rows nobody sees costs more than the search.
        if rows.len() > limit && limit > 0 {
            rows.select_nth_unstable_by(limit - 1, order);
        }
        rows.truncate(limit);
        rows.sort_by(order);
        let mut rows: Vec<Row> = rows.into_iter().map(|(_, _, row)| row).collect();
        if let Some(row) = rows.first_mut() {
            let destination = &self.destinations[row.destination];
            let habitual = destination.visits >= 2 || learned[row.destination] > 0.0;
            if habitual
                && words.len() == 1
                && !demoted.contains(&row.destination)
                && fold(&destination.prefix).starts_with(first)
            {
                row.inline = Some(destination.prefix.clone());
            }
        }
        rows
    }

    /// The user typed `input`, was shown `shown` and picked `chosen` (indices into
    /// [`History::destinations`]): the pick is learned for that input, and row one, if it was
    /// passed over, is one step closer to being demoted for it.
    pub fn picked(&mut self, input: &str, shown: &[usize], chosen: usize, now: i64) {
        let typed = fold(input.trim());
        let count = self.destinations.len();
        if typed.is_empty() || chosen >= count {
            return;
        }
        let mut known = self.picks.iter_mut();
        let pick = match known.find(|p| p.prefix == typed && p.destination == chosen) {
            Some(pick) => {
                pick.score = pick.score * fade(now - pick.ts, PICK_HALF_LIFE_DAYS) + 1.0;
                pick.ts = now;
                pick.clone()
            }
            None => {
                let pick = Pick {
                    prefix: typed.clone(),
                    destination: chosen,
                    score: 1.0,
                    ts: now,
                };
                self.picks.push(pick.clone());
                pick
            }
        };
        // The destination's row first: it may not be written yet (a visit still open).
        let destination = &self.destinations[chosen];
        self.writes.extend([
            HistoryWrite::Destination(destination.row()),
            HistoryWrite::Pick(PickRow {
                prefix: pick.prefix,
                destination: destination.id,
                score: pick.score,
                ts: pick.ts,
            }),
        ]);
        let Some(&first) = shown.first() else {
            return;
        };
        if first == chosen || first >= count || !shown.contains(&chosen) {
            return;
        }
        let skipped = self.demotes.entry((typed.clone(), first)).or_insert(0);
        *skipped += 1;
        let skipped = *skipped;
        let destination = &self.destinations[first];
        self.writes.extend([
            HistoryWrite::Destination(destination.row()),
            HistoryWrite::Demote(DemoteRow {
                prefix: typed,
                destination: destination.id,
                count: skipped,
            }),
        ]);
    }
}
