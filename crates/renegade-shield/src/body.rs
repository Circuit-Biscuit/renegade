//! Layer 3's body filter (pipeline station 5, docs/specs/shield.md): a response a rule names is
//! held until it is complete and changed before the page gets any of it (the engine's
//! [`renegade_engine::EngineDelegate::on_response_body`]). Two kinds so far:
//!
//! - **JSON pruning**, from recipes' `prune`: fields named by path are taken out of a site's
//!   API answers before its scripts exist to see them.
//! - **HTML filtering**, from the filter lists' `##^script:has-text(…)` rules: inline scripts
//!   are taken out of a site's documents before the parser sees them. `adblock` refuses HTML
//!   filtering rules, so they are read here; which sites one applies to is still `adblock`'s
//!   matching (hosts, `example.*`, exceptions): each rule becomes a hide rule for an element
//!   name only Renegade uses, and the site's hide rules name the HTML rules that apply.
//!
//! The ladder is `filter → none`: where Shield is paused nothing is filtered.

use crate::{Shield, site};
use adblock::lists::{FilterSet, ParseOptions};
use regex::bytes::{Regex, RegexBuilder};
use renegade_engine::{Filtered, Request, ResourceKind};
use std::sync::PoisonError;

/// The element name an HTML rule's hide rule stands for (`renegade-html-3`: the fourth rule).
const MARK: &str = "renegade-html-";

/// The lists' HTML filtering rules (`##^`) and their exceptions (`#@#^`), one per line.
pub fn html_rules_in(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .filter(|line| line.contains("##^") || line.contains("#@#^"))
}

/// The HTML rules Shield can apply, and the engine that says which apply where.
#[derive(Default)]
pub(crate) struct Html {
    engine: adblock::Engine,
    rules: Vec<HtmlRule>,
}

struct HtmlRule {
    /// As written after `##^`, for the ledger.
    text: String,
    test: Test,
}

enum Test {
    Text(Vec<u8>),
    Pattern(Regex),
}

impl Test {
    fn matches(&self, content: &[u8]) -> bool {
        match self {
            Test::Text(text) => content
                .windows(text.len().max(1))
                .any(|w| w == text.as_slice()),
            Test::Pattern(pattern) => pattern.is_match(content),
        }
    }
}

/// `script:has-text(…)`, alone or as `html > head > script:has-text(…)`: what the lists use
/// nearly always. Any other HTML rule is left out.
fn html_rule(body: &str) -> Option<HtmlRule> {
    let argument = body
        .strip_prefix("html > head > ")
        .unwrap_or(body)
        .strip_prefix("script:has-text(")?
        .strip_suffix(')')?;
    if argument.is_empty() {
        return None;
    }
    let test = match argument.strip_prefix('/').and_then(|a| a.rsplit_once('/')) {
        Some((pattern, flags)) if flags.chars().all(|f| "dgimsuvy".contains(f)) => {
            let pattern = RegexBuilder::new(pattern)
                .case_insensitive(flags.contains('i'))
                .size_limit(1 << 20)
                .build()
                .ok()?;
            Test::Pattern(pattern)
        }
        _ => Test::Text(argument.as_bytes().to_vec()),
    };
    Some(HtmlRule {
        text: body.to_owned(),
        test,
    })
}

impl Shield {
    /// The filter lists' HTML filtering rules (see [`html_rules_in`]), from now on.
    pub fn set_html_rules(&self, lines: &str) {
        let mut rules: Vec<HtmlRule> = Vec::new();
        let mut hides = String::new();
        for line in lines.lines() {
            let (hosts, marker, body) = match (line.split_once("#@#^"), line.split_once("##^")) {
                (Some((hosts, body)), _) => (hosts, "#@#", body),
                (None, Some((hosts, body))) => (hosts, "##", body),
                (None, None) => continue,
            };
            // A generic rule would hold every document of every site: not taken.
            if hosts.is_empty() || hosts.starts_with('~') {
                continue;
            }
            let at = match rules.iter().position(|r| r.text == body) {
                Some(at) => at,
                None => {
                    let Some(rule) = html_rule(body) else {
                        continue;
                    };
                    rules.push(rule);
                    rules.len() - 1
                }
            };
            hides.push_str(&format!("{hosts}{marker}{MARK}{at}\n"));
        }
        let mut set = FilterSet::new(false);
        set.add_filter_list(hides, ParseOptions::default());
        let html = Html {
            engine: adblock::Engine::new_with_filter_set(set),
            rules,
        };
        *self.html.write().unwrap_or_else(PoisonError::into_inner) = html;
    }

    /// Which HTML rules apply to a document at `url`, by index.
    fn html_for(&self, url: &str) -> Vec<usize> {
        let html = self.html.read().unwrap_or_else(PoisonError::into_inner);
        if html.rules.is_empty() {
            return Vec::new();
        }
        let found = html.engine.url_cosmetic_resources(url).hide_selectors;
        let found = found
            .iter()
            .filter_map(|s| s.strip_prefix(MARK)?.parse().ok());
        let mut found: Vec<usize> = found.filter(|i| *i < html.rules.len()).collect();
        found.sort_unstable();
        found
    }

    /// The recipes' JSON paths for a response from `url` to a page showing `page`.
    fn prune_for(&self, url: &str, page: &str) -> Vec<(String, Vec<Step>)> {
        let Some(page_site) = site(page) else {
            return Vec::new();
        };
        let recipes = self.recipes.read().unwrap_or_else(PoisonError::into_inner);
        let prune = recipes.prune.iter().filter(|(site, pattern, _)| {
            *site == page_site && renegade_recipes::url_matches(url, pattern)
        });
        let paths = prune.flat_map(|(_, _, paths)| paths.iter());
        let paths = paths.filter_map(|path| Some((path.clone(), steps(path)?)));
        paths.collect()
    }

    /// Whether `request`'s response goes through [`Shield::filter_body`]: a site's document
    /// with HTML rules, or an answer a recipe prunes.
    pub(crate) fn filters_body(&self, request: &Request, page: &str) -> bool {
        match request.kind {
            ResourceKind::MainFrame | ResourceKind::SubFrame => {
                !self.html_for(&request.url).is_empty()
                    || !self.prune_for(&request.url, &request.url).is_empty()
            }
            _ => !self.prune_for(&request.url, page).is_empty(),
        }
    }

    /// Station 5: `body`, the whole response to `request`, as the page gets it; `None` if
    /// nothing changes.
    pub fn filter_body(&self, request: &Request, body: &[u8]) -> Option<Filtered> {
        let page = match request.page.is_empty() {
            true => &request.source,
            false => &request.page,
        };
        if self.is_paused_on(page) {
            return None;
        }
        match request.kind {
            ResourceKind::MainFrame | ResourceKind::SubFrame => {
                let found = self.html_for(&request.url);
                let html = self.html.read().unwrap_or_else(PoisonError::into_inner);
                let rules: Vec<&HtmlRule> = found.iter().map(|i| &html.rules[*i]).collect();
                let stripped = strip_scripts(body, &rules);
                drop(html);
                // Then the JSON a page carries inline (`var ytInitialPlayerResponse = {…}`).
                let paths = self.prune_for(&request.url, &request.url);
                let text = stripped.as_ref().map_or(body, |s| &s.body);
                match (prune_inline(text, &paths), stripped) {
                    (Some(mut pruned), Some(stripped)) => {
                        pruned.ledger.splice(0..0, stripped.ledger);
                        Some(pruned)
                    }
                    (pruned, stripped) => pruned.or(stripped),
                }
            }
            _ => prune(body, &self.prune_for(&request.url, page)),
        }
    }
}

/// Takes the inline scripts `rules` name out of an HTML document.
fn strip_scripts(html: &[u8], rules: &[&HtmlRule]) -> Option<Filtered> {
    if rules.is_empty() {
        return None;
    }
    let lower = html.to_ascii_lowercase();
    let mut counts = vec![0u32; rules.len()];
    let mut out = Vec::with_capacity(html.len());
    let (mut kept, mut from) = (0, 0);
    while let Some(at) = find(&lower[from..], b"<script") {
        let start = from + at;
        let after = start + b"<script".len();
        if !matches!(
            lower.get(after),
            Some(b' ' | b'\t' | b'\n' | b'\r' | 0x0c | b'>' | b'/')
        ) {
            from = after;
            continue;
        }
        let Some(open_end) = tag_end(html, after) else {
            break;
        };
        let Some(close) = find(&lower[open_end + 1..], b"</script") else {
            break;
        };
        let content = &html[open_end + 1..open_end + 1 + close];
        let close = open_end + 1 + close;
        let end = find(&lower[close..], b">").map_or(lower.len(), |n| close + n + 1);
        if let Some(i) = rules.iter().position(|rule| rule.test.matches(content)) {
            counts[i] += 1;
            out.extend_from_slice(&html[kept..start]);
            kept = end;
        }
        from = end;
    }
    if counts.iter().all(|n| *n == 0) {
        return None;
    }
    out.extend_from_slice(&html[kept..]);
    let ledger = rules.iter().zip(counts).filter(|(_, n)| *n > 0);
    let ledger = ledger.map(|(rule, n)| (format!("html filter: {}", rule.text), n));
    Some(Filtered {
        body: out,
        ledger: ledger.collect(),
    })
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// The `>` that ends a tag whose attributes start at `from`, past quoted values.
fn tag_end(html: &[u8], from: usize) -> Option<usize> {
    let mut quote = None;
    for (i, c) in html.iter().enumerate().skip(from) {
        match (quote, *c) {
            (None, b'"' | b'\'') => quote = Some(*c),
            (Some(q), c) if c == q => quote = None,
            (None, b'>') => return Some(i),
            _ => {}
        }
    }
    None
}

/// A step of a JSON path: `a.b`, `a.*` (every key), `a[]` (every element), `a[?]` or `a[-]`
/// (the elements in which the rest of the path is found, removed whole).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Key(String),
    AnyKey,
    Each,
    EachWhere,
    /// `**`: here, and at every depth below (a feed's ad item, wherever the feed nests it).
    AnyDepth,
}

/// A recipe's path (`items[?].promoted`, `adSlots`) as steps.
pub(crate) fn steps(path: &str) -> Option<Vec<Step>> {
    let mut steps = Vec::new();
    for part in path.split('.') {
        let (key, each) = match part.find('[') {
            Some(at) => (&part[..at], Some(&part[at..])),
            None => (part, None),
        };
        match key {
            "" if each.is_none() => return None,
            "" => {}
            "*" => steps.push(Step::AnyKey),
            "**" => steps.push(Step::AnyDepth),
            key => steps.push(Step::Key(key.to_owned())),
        }
        match each {
            None => {}
            Some("[]") => steps.push(Step::Each),
            Some("[?]" | "[-]") => steps.push(Step::EachWhere),
            Some(_) => return None,
        }
    }
    (!steps.is_empty()).then_some(steps)
}

/// Takes `paths` out of a JSON document (with an anti-JSON-hijacking prefix such as `)]}'`
/// kept as it was). Lossless: the document is not written again, only the members and elements
/// that go are cut out of its text, so every key order, number and string the page gets is the
/// server's own. A document that is not JSON, or nests deeper than [`DEPTH_MAX`], stays as it
/// is.
fn prune(body: &[u8], paths: &[(String, Vec<Step>)]) -> Option<Filtered> {
    if paths.is_empty() {
        return None;
    }
    let start = body.iter().position(|c| *c == b'{' || *c == b'[')?;
    let prefix = &body[..start];
    if !prefix.iter().all(|c| c.is_ascii_whitespace()) && !prefix.starts_with(b")]}'") {
        return None;
    }
    let (root, end) = parse(body, start, 0)?;
    if !body[end..].iter().all(|c| c.is_ascii_whitespace()) {
        return None;
    }
    let mut cut = Cut::default();
    let mut ledger = Vec::new();
    for (path, steps) in paths {
        let n = prune_at(&root, steps, &mut cut);
        if n > 0 {
            ledger.push((format!("pruned: {path}"), n));
        }
    }
    if ledger.is_empty() {
        return None;
    }
    let mut out = prefix.to_vec();
    render(body, &root, &cut, &mut out);
    out.extend_from_slice(&body[end..]);
    Some(Filtered { body: out, ledger })
}

/// How deep a document may nest for the pruner: a server could send one that would take the
/// parser's stack.
const DEPTH_MAX: usize = 256;

/// A JSON value's place in the text.
struct Node {
    start: usize,
    end: usize,
    kind: Kind,
}

enum Kind {
    /// Members: the key, decoded, where the member starts (its key), and the value.
    Object(Vec<(String, usize, Node)>),
    Array(Vec<Node>),
    Scalar,
}

/// The members and elements to cut, by their container's start and their index in it.
#[derive(Default)]
struct Cut(std::collections::HashSet<(usize, usize)>);

fn space(text: &[u8], mut at: usize) -> usize {
    while text
        .get(at)
        .is_some_and(|c| matches!(c, b' ' | b'\t' | b'\n' | b'\r'))
    {
        at += 1;
    }
    at
}

/// The value at `at` and where it ends.
fn parse(text: &[u8], at: usize, depth: usize) -> Option<(Node, usize)> {
    if depth > DEPTH_MAX {
        return None;
    }
    let node = |kind, end| {
        Some((
            Node {
                start: at,
                end,
                kind,
            },
            end,
        ))
    };
    match text.get(at)? {
        b'{' => {
            let mut members = Vec::new();
            let mut i = space(text, at + 1);
            if text.get(i) == Some(&b'}') {
                return node(Kind::Object(members), i + 1);
            }
            loop {
                let key_start = i;
                let (key, after) = string(text, i)?;
                i = space(text, after);
                (text.get(i) == Some(&b':')).then_some(())?;
                let (value, after) = parse(text, space(text, i + 1), depth + 1)?;
                members.push((key, key_start, value));
                i = space(text, after);
                match text.get(i)? {
                    b',' => i = space(text, i + 1),
                    b'}' => return node(Kind::Object(members), i + 1),
                    _ => return None,
                }
            }
        }
        b'[' => {
            let mut items = Vec::new();
            let mut i = space(text, at + 1);
            if text.get(i) == Some(&b']') {
                return node(Kind::Array(items), i + 1);
            }
            loop {
                let (value, after) = parse(text, i, depth + 1)?;
                items.push(value);
                i = space(text, after);
                match text.get(i)? {
                    b',' => i = space(text, i + 1),
                    b']' => return node(Kind::Array(items), i + 1),
                    _ => return None,
                }
            }
        }
        b'"' => {
            let (_, end) = string(text, at)?;
            node(Kind::Scalar, end)
        }
        c if c.is_ascii_alphanumeric() || *c == b'-' => {
            let end = at
                + text[at..]
                    .iter()
                    .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'+' | b'.'))
                    .count();
            let word = &text[at..end];
            let number = word
                .iter()
                .all(|c| c.is_ascii_digit() || matches!(c, b'-' | b'+' | b'.' | b'e' | b'E'));
            (number || matches!(word, b"true" | b"false" | b"null")).then_some(())?;
            node(Kind::Scalar, end)
        }
        _ => None,
    }
}

/// The string at `at`, decoded, and where it ends.
fn string(text: &[u8], at: usize) -> Option<(String, usize)> {
    (text.get(at) == Some(&b'"')).then_some(())?;
    let mut out = Vec::new();
    let mut i = at + 1;
    loop {
        match *text.get(i)? {
            b'"' => return Some((String::from_utf8_lossy(&out).into_owned(), i + 1)),
            b'\\' => {
                let escaped = *text.get(i + 1)?;
                i += 2;
                let c = match escaped {
                    b'n' => '\n',
                    b't' => '\t',
                    b'r' => '\r',
                    b'b' => '\u{8}',
                    b'f' => '\u{c}',
                    b'u' => {
                        let hex = std::str::from_utf8(text.get(i..i + 4)?).ok()?;
                        i += 4;
                        char::from_u32(u32::from_str_radix(hex, 16).ok()?).unwrap_or('\u{fffd}')
                    }
                    other => char::from(other),
                };
                let mut buffer = [0; 4];
                out.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
}

/// Takes `paths` out of the JSON an HTML document assigns inline, losslessly: a path's first
/// key names the variable (`ytInitialPlayerResponse.adPlacements` for `var
/// ytInitialPlayerResponse = {…};`, or `window["ytInitialPlayerResponse"] = …`), the rest is
/// a path in its value.
fn prune_inline(html: &[u8], paths: &[(String, Vec<Step>)]) -> Option<Filtered> {
    let mut names: Vec<&str> = paths
        .iter()
        .filter_map(|(_, steps)| match steps.first() {
            Some(Step::Key(name)) if steps.len() > 1 => Some(name.as_str()),
            _ => None,
        })
        .collect();
    names.sort_unstable();
    names.dedup();
    // Each variable's value in the text, by where it starts.
    let mut values: Vec<(&str, Node)> = Vec::new();
    for name in names {
        if let Some(value) = assigned(html, name) {
            values.push((name, value));
        }
    }
    let mut cut = Cut::default();
    let mut ledger = Vec::new();
    for (path, steps) in paths {
        let Some((Step::Key(name), rest)) = steps.split_first() else {
            continue;
        };
        let n: u32 = values
            .iter()
            .filter(|(v, _)| v == name)
            .map(|(_, value)| prune_at(value, rest, &mut cut))
            .sum();
        if n > 0 {
            ledger.push((format!("pruned: {path}"), n));
        }
    }
    if ledger.is_empty() {
        return None;
    }
    values.sort_by_key(|(_, value)| value.start);
    let mut out = Vec::with_capacity(html.len());
    let mut kept = 0;
    for (_, value) in &values {
        out.extend_from_slice(&html[kept..value.start]);
        render(html, value, &cut, &mut out);
        kept = value.end;
    }
    out.extend_from_slice(&html[kept..]);
    Some(Filtered { body: out, ledger })
}

/// The JSON value the first assignment to `name` gives (`name = {`, `name"] = [`), parsed.
fn assigned(html: &[u8], name: &str) -> Option<Node> {
    let mut from = 0;
    while let Some(at) = find(&html[from..], name.as_bytes()) {
        let start = from + at;
        from = start + name.len();
        let before = start.checked_sub(1).map(|i| html[i]);
        if before.is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'$') {
            continue;
        }
        let mut i = from;
        if matches!(html.get(i), Some(b'"' | b'\'')) && html.get(i + 1) == Some(&b']') {
            i += 2;
        }
        i = space(html, i);
        if html.get(i) != Some(&b'=') || html.get(i + 1) == Some(&b'=') {
            continue;
        }
        i = space(html, i + 1);
        if matches!(html.get(i), Some(b'{' | b'['))
            && let Some((node, _)) = parse(html, i, 0)
        {
            return Some(node);
        }
    }
    None
}

/// Marks the path's members and elements to cut: how many.
fn prune_at(node: &Node, steps: &[Step], cut: &mut Cut) -> u32 {
    let Some((step, rest)) = steps.split_first() else {
        return 0;
    };
    if *step == Step::AnyDepth {
        // The rest of the path, here and below.
        let here = prune_at(node, rest, cut);
        let below: u32 = match &node.kind {
            Kind::Object(members) => members.iter().map(|m| prune_at(&m.2, steps, cut)).sum(),
            Kind::Array(items) => items.iter().map(|item| prune_at(item, steps, cut)).sum(),
            Kind::Scalar => 0,
        };
        return here.saturating_add(below);
    }
    let mut n = 0u32;
    let mut mark = |index: usize| {
        if cut.0.insert((node.start, index)) {
            n = n.saturating_add(1);
        }
    };
    match (step, &node.kind) {
        (Step::Key(key), Kind::Object(members)) if rest.is_empty() => {
            members
                .iter()
                .enumerate()
                .filter(|(_, m)| m.0 == *key)
                .for_each(|(i, _)| mark(i));
        }
        (Step::AnyKey, Kind::Object(members)) if rest.is_empty() => {
            (0..members.len()).for_each(mark)
        }
        (Step::EachWhere, Kind::Array(items)) => {
            let found = items
                .iter()
                .enumerate()
                .filter(|(_, item)| rest.is_empty() || has(item, rest));
            found.for_each(|(i, _)| mark(i));
        }
        (Step::Key(key), Kind::Object(members)) => {
            let found = members.iter().filter(|m| m.0 == *key);
            return found.map(|m| prune_at(&m.2, rest, cut)).sum();
        }
        (Step::AnyKey | Step::Each, Kind::Object(members)) => {
            return members.iter().map(|m| prune_at(&m.2, rest, cut)).sum();
        }
        (Step::AnyKey | Step::Each, Kind::Array(items)) => {
            return items.iter().map(|item| prune_at(item, rest, cut)).sum();
        }
        _ => {}
    }
    n
}

/// Whether the path is found in `node`.
fn has(node: &Node, steps: &[Step]) -> bool {
    let Some((step, rest)) = steps.split_first() else {
        return true;
    };
    if *step == Step::AnyDepth {
        return has(node, rest)
            || match &node.kind {
                Kind::Object(members) => members.iter().any(|m| has(&m.2, steps)),
                Kind::Array(items) => items.iter().any(|item| has(item, steps)),
                Kind::Scalar => false,
            };
    }
    match (step, &node.kind) {
        (Step::Key(key), Kind::Object(members)) => {
            members.iter().any(|m| m.0 == *key && has(&m.2, rest))
        }
        (Step::AnyKey | Step::Each | Step::EachWhere, Kind::Object(members)) => {
            members.iter().any(|m| has(&m.2, rest))
        }
        (Step::AnyKey | Step::Each | Step::EachWhere, Kind::Array(items)) => {
            items.iter().any(|item| has(item, rest))
        }
        _ => false,
    }
}

/// Whether anything inside `node` is cut.
fn touched(node: &Node, cut: &Cut) -> bool {
    match &node.kind {
        Kind::Object(members) => {
            (0..members.len()).any(|i| cut.0.contains(&(node.start, i)))
                || members.iter().any(|m| touched(&m.2, cut))
        }
        Kind::Array(items) => {
            (0..items.len()).any(|i| cut.0.contains(&(node.start, i)))
                || items.iter().any(|item| touched(item, cut))
        }
        Kind::Scalar => false,
    }
}

/// Writes `node` with its cut members and elements left out: what nothing touched is copied as
/// the text has it; a container something was cut from keeps the rest, comma-separated.
fn render(text: &[u8], node: &Node, cut: &Cut, out: &mut Vec<u8>) {
    if !touched(node, cut) {
        out.extend_from_slice(&text[node.start..node.end]);
        return;
    }
    let mut first = true;
    let mut separate = |out: &mut Vec<u8>| {
        if !std::mem::take(&mut first) {
            out.push(b',');
        }
    };
    match &node.kind {
        Kind::Object(members) => {
            out.push(b'{');
            for (i, (_, key_start, value)) in members.iter().enumerate() {
                if cut.0.contains(&(node.start, i)) {
                    continue;
                }
                separate(out);
                // The key, the colon and the space around it as they were.
                out.extend_from_slice(&text[*key_start..value.start]);
                render(text, value, cut, out);
            }
            out.push(b'}');
        }
        Kind::Array(items) => {
            out.push(b'[');
            for (i, item) in items.iter().enumerate() {
                if cut.0.contains(&(node.start, i)) {
                    continue;
                }
                separate(out);
                render(text, item, cut, out);
            }
            out.push(b']');
        }
        Kind::Scalar => out.extend_from_slice(&text[node.start..node.end]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn paths(list: &[&str]) -> Vec<(String, Vec<Step>)> {
        list.iter()
            .map(|p| (p.to_string(), steps(p).unwrap()))
            .collect()
    }

    #[test]
    fn json_paths_take_out_fields_and_the_elements_they_are_in() {
        let body = json!({
            "adSlots": [1, 2],
            "items": [
                { "id": 1, "promoted": true },
                { "id": 2 },
                { "id": 3, "promoted": { "by": "x" } },
            ],
            "player": { "ads": { "a": 1 }, "title": "t" },
            "feed": [{ "tracking": 1, "text": "a" }, { "tracking": 2, "text": "b" }],
        })
        .to_string();
        let pruned = prune(
            body.as_bytes(),
            &paths(&[
                "adSlots",
                "items[?].promoted",
                "player.ads",
                "feed[].tracking",
                "missing.path",
            ]),
        )
        .unwrap();
        let value: Value = serde_json::from_slice(&pruned.body).unwrap();
        assert_eq!(
            value,
            json!({
                "items": [{ "id": 2 }],
                "player": { "title": "t" },
                "feed": [{ "text": "a" }, { "text": "b" }],
            })
        );
        assert_eq!(
            pruned.ledger,
            [
                ("pruned: adSlots".to_owned(), 1),
                ("pruned: items[?].promoted".to_owned(), 2),
                ("pruned: player.ads".to_owned(), 1),
                ("pruned: feed[].tracking".to_owned(), 2),
            ]
        );
    }

    #[test]
    fn what_is_not_json_or_has_nothing_to_prune_is_left_alone() {
        let ads = paths(&["ads"]);
        assert_eq!(prune(b"<html>ads</html>", &ads), None);
        assert_eq!(prune(br#"{"other": 1}"#, &ads), None);
        assert_eq!(prune(br#"{"ads": 1"#, &ads), None);
        // A prefix against JSON hijacking stays.
        let pruned = prune(b")]}'\n{\"ads\": 1, \"x\": 2}", &ads).unwrap();
        assert_eq!(pruned.body, b")]}'\n{\"x\": 2}");
        // Not quite JSON, or nested past what the pruner takes: left alone.
        assert_eq!(prune(br#"{"ads": 1,}"#, &ads), None);
        assert_eq!(prune(br#"{"ads": 1} x"#, &ads), None);
        assert_eq!(prune(br#"{"ads": nope}"#, &ads), None);
        let deep = format!(
            "{}{{\"ads\":1}}{}",
            "[".repeat(DEPTH_MAX + 5),
            "]".repeat(DEPTH_MAX + 5)
        );
        assert_eq!(prune(deep.as_bytes(), &ads), None);
        assert_eq!(steps("a..b"), None);
        assert_eq!(steps("a[x]"), None);
        assert_eq!(
            steps("a.*"),
            Some(vec![Step::Key("a".into()), Step::AnyKey])
        );
    }

    #[test]
    fn pruning_changes_nothing_but_the_pruned_paths() {
        // Key order, big numbers, floats as written, escapes, spacing: all the server's own.
        let body = "{\n  \"zeta\": 12345678901234567890123,\n  \"alpha\": 1.50e3,\n  \"ad\\u0053lots\": [1, 2],\n  \"items\": [ {\"id\": 9007199254740993, \"promoted\": true}, {\"id\": 2, \"text\": \"a\\\"b\"} ],\n  \"keep\": {\"b\": 1,  \"a\": 2}\n}\n";
        let pruned = prune(body.as_bytes(), &paths(&["adSlots", "items[?].promoted"])).unwrap();
        let out = String::from_utf8(pruned.body).unwrap();
        assert_eq!(
            out,
            "{\"zeta\": 12345678901234567890123,\"alpha\": 1.50e3,\"items\": [{\"id\": 2, \"text\": \"a\\\"b\"}],\"keep\": {\"b\": 1,  \"a\": 2}}\n"
        );
        assert_eq!(
            pruned.ledger,
            [
                ("pruned: adSlots".to_owned(), 1),
                ("pruned: items[?].promoted".to_owned(), 1)
            ]
        );
        // A document nothing is cut from is not touched at all.
        assert_eq!(prune(body.as_bytes(), &paths(&["missing"])), None);
        // Every key of that name goes, and `a[?]` alone empties the array.
        let pruned = prune(
            br#"{"ad": 1, "x": [1, 2], "ad": 2}"#,
            &paths(&["ad", "x[?]"]),
        )
        .unwrap();
        assert_eq!(pruned.body, br#"{"x": []}"#);
    }

    const PAGE: &str = "<html><head><script src=\"/app.js\"></script>\
        <SCRIPT type='text/javascript'>var adserverDomain = 'x';</SCRIPT>\
        <script data-x=\"a>b\">console.log('fine')</script>\
        <script>if (runCount > 3) wall()</script></head><body><p>scripts and text</p></body></html>";

    fn shield() -> Shield {
        let shield = Shield::new(adblock::Engine::default(), []);
        shield.set_html_rules(
            "news.example##^script:has-text(adserverDomain)\n\
             news.example,other.example##^script:has-text(/runcount\\s*>/i)\n\
             other.example#@#^script:has-text(/runcount\\s*>/i)\n\
             news.example##^responseheader(set-cookie)\n\
             ##^script:has-text(everywhere)",
        );
        shield
    }

    fn document(url: &str) -> Request {
        Request {
            url: url.into(),
            page: url.into(),
            source: url.into(),
            kind: ResourceKind::MainFrame,
            ..Request::default()
        }
    }

    #[test]
    fn html_rules_take_their_scripts_out_of_their_sites_documents() {
        let shield = shield();
        let news = document("https://www.news.example/story");
        assert!(shield.filters_body(&news, &news.page));
        let filtered = shield.filter_body(&news, PAGE.as_bytes()).unwrap();
        let html = String::from_utf8(filtered.body).unwrap();
        assert!(!html.contains("adserverDomain") && !html.contains("runCount"));
        assert!(
            html.contains("/app.js")
                && html.contains("console.log('fine')")
                && html.contains("<p>scripts and text</p>")
        );
        assert_eq!(
            filtered.ledger,
            [
                ("html filter: script:has-text(adserverDomain)".to_owned(), 1),
                (
                    "html filter: script:has-text(/runcount\\s*>/i)".to_owned(),
                    1
                ),
            ]
        );
        // The exception, another site, a generic rule, a rule that is not a script's.
        let other = document("https://other.example/");
        assert!(!shield.filters_body(&other, &other.page));
        let third = document("https://third.example/");
        assert!(!shield.filters_body(&third, &third.page));
        assert_eq!(shield.filter_body(&third, PAGE.as_bytes()), None);
        // Paused: nothing.
        shield.set_paused("news.example", true);
        assert_eq!(shield.filter_body(&news, PAGE.as_bytes()), None);
    }

    #[test]
    fn scripts_are_found_as_a_parser_would() {
        let rule = html_rule("script:has-text(ad)").unwrap();
        let rules = [&rule];
        // `<scripts>` is not a script; a `>` in a quoted attribute does not end the tag.
        let html = b"<scripts>ad</scripts><script a='>'>ad()</script >after";
        let filtered = strip_scripts(html, &rules).unwrap();
        assert_eq!(filtered.body, b"<scripts>ad</scripts>after");
        // An unclosed script is left as it is.
        assert_eq!(strip_scripts(b"<script>ad(", &rules), None);
    }

    #[test]
    fn a_recipes_prune_rules_filter_its_sites_answers_only() {
        let shield = Shield::new(adblock::Engine::default(), []);
        let limits = include_str!("../../../packs/shield-core/recipe-limits.json");
        let limits = renegade_recipes::Limits::from_json(limits).unwrap();
        let recipe = json!({
            "id": "user:news.example:1", "site": "news.example", "origin": "user", "version": 1,
            "created": "2026-11-24",
            "prune": [{ "url": "*://api.news.example/feed*", "paths": ["adSlots"] }],
        });
        let recipe = renegade_recipes::validate(&recipe.to_string(), &limits).unwrap();
        shield.set_recipes(&renegade_recipes::compile(&[&recipe]));
        let xhr = |url: &str, page: &str| Request {
            url: url.into(),
            page: page.into(),
            source: page.into(),
            method: "GET".into(),
            kind: ResourceKind::Xhr,
            ..Request::default()
        };
        let feed = xhr(
            "https://api.news.example/feed?page=2",
            "https://www.news.example/",
        );
        let filtered = |request: &Request| matches!(shield.check(request), renegade_engine::Verdict::Rewrite(r) if r.filter_body);
        assert!(filtered(&feed));
        assert!(!filtered(&xhr(
            "https://api.news.example/feed",
            "https://other.example/"
        )));
        assert!(!filtered(&xhr(
            "https://api.news.example/user",
            "https://www.news.example/"
        )));
        let pruned = shield
            .filter_body(&feed, br#"{"adSlots": [1], "items": []}"#)
            .unwrap();
        assert_eq!(pruned.body, br#"{"items": []}"#);
        assert_eq!(pruned.ledger, [("pruned: adSlots".to_owned(), 1)]);
        // Paused on the site: neither asked for nor done.
        shield.set_paused("news.example", true);
        assert!(!filtered(&feed));
        assert_eq!(shield.filter_body(&feed, br#"{"adSlots": [1]}"#), None);
    }

    /// The `sites` pack's YouTube recipe on recorded answers (tests/fixtures/youtube): no ad
    /// placement, ad slot or promoted item comes out, and everything else does.
    #[test]
    fn the_youtube_pack_takes_the_ads_out_of_recorded_answers() {
        let shield = Shield::new(adblock::Engine::default(), []);
        let limits = include_str!("../../../packs/shield-core/recipe-limits.json");
        let limits = renegade_recipes::Limits::from_json(limits).unwrap();
        let pack = include_str!("../../../packs/sites/youtube.json");
        let recipe = renegade_recipes::validate(pack, &limits).unwrap();
        shield.set_recipes(&renegade_recipes::compile(&[&recipe]));
        let watch = "https://www.youtube.com/watch?v=VIDEOID00AA";
        let fixtures =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/youtube");
        let ads = [
            "adPlacements",
            "playerAds",
            "adSlots",
            "adBreakHeartbeatParams",
            "adSlotRenderer",
            "promotedSparklesWebRenderer",
            "compactPromotedVideoRenderer",
            "searchPyvRenderer",
            "promotedVideoRenderer",
            "statementBannerRenderer",
            "\"isAd\":true",
        ];
        let cases = [
            (
                "player.json",
                "https://www.youtube.com/youtubei/v1/player?prettyPrint=false",
                ResourceKind::Xhr,
                vec!["videoDetails", "streamingData", "VIDEOID00AA"],
            ),
            (
                "next.json",
                "https://www.youtube.com/youtubei/v1/next?prettyPrint=false",
                ResourceKind::Xhr,
                vec!["VIDEOID00BB", "VIDEOID00DD", "videoPrimaryInfoRenderer"],
            ),
            (
                "browse.json",
                "https://www.youtube.com/youtubei/v1/browse?prettyPrint=false",
                ResourceKind::Xhr,
                vec!["VIDEOID00EE", "VIDEOID00FF", "feedTabbedHeaderRenderer"],
            ),
            (
                "search.json",
                "https://www.youtube.com/youtubei/v1/search?prettyPrint=false",
                ResourceKind::Xhr,
                vec!["VIDEOID0011", "VIDEOID0033"],
            ),
            (
                "reel.json",
                "https://www.youtube.com/youtubei/v1/reel/reel_watch_sequence?prettyPrint=false",
                ResourceKind::Xhr,
                vec!["VIDEOID0044", "VIDEOID0066"],
            ),
            (
                "watch.html",
                watch,
                ResourceKind::MainFrame,
                vec![
                    "videoDetails",
                    "microformat",
                    "VIDEOID00BB",
                    "var meta = document.createElement('meta');",
                    "ytcsi",
                ],
            ),
        ];
        for (file, url, kind, kept) in cases {
            let body = std::fs::read(fixtures.join(file)).unwrap();
            let request = Request {
                url: url.into(),
                page: watch.into(),
                source: watch.into(),
                method: "POST".into(),
                kind,
                ..Request::default()
            };
            assert!(shield.filters_body(&request, watch), "{file}: not filtered");
            let filtered = shield
                .filter_body(&request, &body)
                .unwrap_or_else(|| panic!("{file}: nothing taken out"));
            let out = String::from_utf8(filtered.body).unwrap();
            for ad in ads {
                assert!(!out.contains(ad), "{file}: {ad} is still there");
            }
            for text in kept {
                assert!(out.contains(text), "{file}: {text} went too");
            }
            if file.ends_with(".json") {
                serde_json::from_str::<Value>(&out).unwrap_or_else(|e| panic!("{file}: {e}"));
            }
            assert!(
                filtered
                    .ledger
                    .iter()
                    .all(|(rule, n)| rule.starts_with("pruned: ") && *n > 0)
            );
        }
        // Not on another site's pages, nor where Shield is paused.
        let elsewhere = Request {
            url: "https://www.youtube.com/youtubei/v1/player".into(),
            page: "https://news.example/".into(),
            source: "https://news.example/".into(),
            kind: ResourceKind::Xhr,
            ..Request::default()
        };
        assert!(!shield.filters_body(&elsewhere, &elsewhere.page));
        shield.set_paused("youtube.com", true);
        let player = std::fs::read(fixtures.join("player.json")).unwrap();
        let request = Request {
            url: "https://www.youtube.com/youtubei/v1/player".into(),
            page: watch.into(),
            kind: ResourceKind::Xhr,
            ..Request::default()
        };
        assert_eq!(shield.filter_body(&request, &player), None);
    }

    #[test]
    fn any_depth_finds_an_ad_wherever_a_feed_nests_it() {
        let body = br#"{"a": [{"x": 1}, {"ad": 1}], "b": {"c": [[{"ad": 2}], {"d": {"ad": 3}}]}, "ad": 4}"#;
        let pruned = prune(body, &paths(&["**[?].ad"])).unwrap();
        assert_eq!(
            pruned.body,
            br#"{"a": [{"x": 1}],"b": {"c": [[],{"d": {"ad": 3}}]},"ad": 4}"#
        );
        assert_eq!(pruned.ledger, [("pruned: **[?].ad".to_owned(), 2)]);
        let html = b"<script>window[\"data\"] = {\"items\": [{\"ad\": 1}, {\"v\": 2}]};</script><script>var other = {\"ad\": 1};</script>";
        let pruned = prune_inline(html, &paths(&["data.items[?].ad", "missing.ad"])).unwrap();
        assert_eq!(pruned.body, b"<script>window[\"data\"] = {\"items\": [{\"v\": 2}]};</script><script>var other = {\"ad\": 1};</script>");
    }
}
