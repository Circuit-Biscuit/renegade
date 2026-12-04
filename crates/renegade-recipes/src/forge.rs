//! What Forge shows the model of a page, and what it remembers of the fix (docs/specs/recipes.md,
//! Forge; D84). The page is untrusted: this only cuts it down, and nothing in it is acted on.

use crate::{Fingerprint, Recipe};

/// Elements whose content a model needs nothing of.
const SKIPPED: [&str; 7] = [
    "script", "style", "noscript", "template", "svg", "head", "iframe",
];
/// Elements dropped, their content kept: formatting and vectors' parts.
const DROPPED: [&str; 12] = [
    "b", "i", "em", "strong", "br", "wbr", "path", "meta", "link", "source", "u", "small",
];
/// Words of a text run kept.
const WORDS: usize = 8;

/// The live HTML of a page as an outline of at most `max` bytes: its elements with their
/// `id`, `class`, `role` and `aria-label`, the host of each `href` and `src`, the names of
/// `data-ad…` attributes, and each run of text cut to a few words. Scripts, styles, frames'
/// markup, comments and the `head` are dropped.
// ponytail: from the HTML, so no sizes or positions; an outline from the page agent (which can
// measure) if the model needs them to tell an ad from content.
pub fn outline(html: &str, max: usize) -> String {
    let mut out = String::new();
    let mut rest = html;
    while !rest.is_empty() && out.len() < max {
        let Some(at) = rest.find('<') else {
            text(&mut out, rest);
            break;
        };
        text(&mut out, &rest[..at]);
        rest = &rest[at..];
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = after.find("-->").map_or("", |end| &after[end + 3..]);
            continue;
        }
        let end = tag_end(rest);
        let tag = &rest[1..end.saturating_sub(1).max(1)];
        rest = &rest[end..];
        let closing = tag.starts_with('/');
        let name: String = (tag.trim_start_matches('/').chars())
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect::<String>()
            .to_ascii_lowercase();
        if name.is_empty() || DROPPED.contains(&name.as_str()) {
            continue;
        }
        if closing {
            out.push_str(&format!("</{name}>"));
            continue;
        }
        if SKIPPED.contains(&name.as_str()) {
            let close = format!("</{name}");
            let lower = rest.to_ascii_lowercase();
            rest = match lower.find(&close) {
                Some(i) => &rest[i + tag_end(&rest[i..])..],
                None => "",
            };
            if name == "iframe" {
                out.push_str(&format!("<iframe{}></iframe>", attributes(tag)));
            }
            continue;
        }
        out.push_str(&format!("<{name}{}>", attributes(&tag[name.len()..])));
    }
    if out.len() >= max {
        let mut cut = max;
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
        out.push_str("\n[the rest of the page is cut]");
    }
    out
}

/// The index just past the `>` that ends the tag `rest` starts with, quotes respected.
fn tag_end(rest: &str) -> usize {
    let mut quote = None;
    for (i, c) in rest.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '>') => return i + 1,
            _ => {}
        }
    }
    rest.len()
}

/// The attributes of a tag a model may need, as ` name="value"`.
fn attributes(tag: &str) -> String {
    let mut out = String::new();
    let mut rest = tag;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        let name_end = rest
            .find(|c: char| c.is_whitespace() || c == '=' || c == '>' || c == '/')
            .unwrap_or(rest.len());
        if name_end == 0 {
            return out;
        }
        let name = rest[..name_end].to_ascii_lowercase();
        rest = rest[name_end..].trim_start();
        let mut value = "";
        if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            let (v, r) = match after.chars().next() {
                Some(q @ ('"' | '\'')) => {
                    let body = &after[1..];
                    let end = body.find(q).unwrap_or(body.len());
                    (&body[..end], body.get(end + 1..).unwrap_or(""))
                }
                _ => {
                    let end = after.find(char::is_whitespace).unwrap_or(after.len());
                    (&after[..end], &after[end..])
                }
            };
            (value, rest) = (v, r);
        }
        let kept = match name.as_str() {
            "id" | "role" => Some(cut(value, 60)),
            "class" => Some(cut(value, 100)),
            "aria-label" => Some(cut(value, 40)),
            "href" | "src" => host(value).map(|h| format!("//{h}")),
            n if n.starts_with("data-ad") => Some(String::new()),
            _ => None,
        };
        match kept {
            Some(v) if v.is_empty() => out.push_str(&format!(" {name}")),
            Some(v) => out.push_str(&format!(" {name}=\"{}\"", v.replace('"', "'"))),
            None => {}
        }
    }
}

fn cut(value: &str, max: usize) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}

/// The host of an absolute or protocol-relative address.
fn host(url: &str) -> Option<&str> {
    let rest = url.split_once("//")?.1;
    let host = rest.split(['/', '?', '#', ':']).next()?;
    (!host.is_empty()).then_some(host)
}

/// A run of text, its first words.
fn text(out: &mut String, run: &str) {
    let words: Vec<&str> = run.split_whitespace().take(WORDS + 1).collect();
    if words.is_empty() {
        return;
    }
    if !out.is_empty() && !out.ends_with('>') {
        out.push(' ');
    }
    out.push_str(&words[..words.len().min(WORDS)].join(" "));
    if words.len() > WORDS {
        out.push('…');
    }
}

/// What a recipe acted on, to tell later that the site changed: its own fingerprint, else the
/// selectors of its cosmetic rules and steps and the hosts of its network rules, 20 of each.
pub fn fingerprint(recipe: &Recipe) -> Fingerprint {
    let mut found = recipe.fingerprint.clone();
    if found.selectors.is_empty() && found.hosts.is_empty() {
        derive(recipe, &mut found);
    }
    // An extractor's fields that must match: the page it was written for has them (D97).
    if let Some(reforge) = &recipe.reforge {
        let f = &reforge.fields;
        let fields = [&f.byline, &f.date, &f.body, &f.media, &f.next];
        let fields = std::iter::once(&f.title).chain(fields.into_iter().flatten());
        for field in fields.filter(|f| !f.optional) {
            if !found.selectors.contains(&field.sel) {
                found.selectors.push(field.sel.clone());
            }
        }
    }
    found.selectors.truncate(20);
    found.hosts.truncate(20);
    found
}

/// The selectors of `recipe`'s cosmetic rules and steps and the hosts of its network rules.
fn derive(recipe: &Recipe, found: &mut Fingerprint) {
    for filter in &recipe.filters {
        if let Some((_, selector)) = filter.split_once("##") {
            if !selector.starts_with("+js(") && !found.selectors.contains(&selector.to_owned()) {
                found.selectors.push(selector.to_owned());
            }
        } else if let Some(rest) = filter.strip_prefix("||") {
            let host = rest.split(['^', '/', '$']).next().unwrap_or_default();
            if !host.is_empty() && !found.hosts.contains(&host.to_owned()) {
                found.hosts.push(host.to_owned());
            }
        }
    }
    for step in &recipe.steps {
        if let Some(sel) = step.sel.as_ref().filter(|s| !found.selectors.contains(s)) {
            found.selectors.push(sel.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn an_outline_keeps_structure_and_drops_the_rest() {
        let html = r#"<!doctype html><html><head><title>T</title><script>var a = "<div>";</script></head>
            <body class="home"><!-- a comment <div> -->
            <div id="main" class="article  body" onclick="steal()" style="color:red">
              <p>One two three four five six seven eight nine ten</p>
              <a href="https://shop.example/buy?id=1"><b>Buy</b> now</a>
              <aside class="ad-rail" data-ad-slot="7" data-x="1"><img src="//ads.example/x.png" alt='a "b"'></aside>
              <iframe src="https://ads.example/frame"><p>fallback</p></iframe>
              <svg><path d="M0"/></svg><style>.x{}</style>
            </div></body></html>"#;
        let outline = outline(html, 10_000);
        assert_eq!(
            outline,
            "<html><body class=\"home\"><div id=\"main\" class=\"article body\">\
             <p>One two three four five six seven eight…</p><a href=\"//shop.example\">Buy now</a>\
             <aside class=\"ad-rail\" data-ad-slot><img src=\"//ads.example\"></aside>\
             <iframe src=\"//ads.example\"></iframe></div></body></html>"
        );
        let short = super::outline(html, 40);
        assert!(short.ends_with("[the rest of the page is cut]"));
        assert!(short.len() < 40 + 40);
    }

    #[test]
    fn a_fingerprint_is_what_the_recipe_acted_on() {
        let recipe: Recipe = serde_json::from_value(serde_json::json!({
            "id": "forge:news.example:1", "site": "news.example", "origin": "forge",
            "version": 1, "created": "2026-11-25",
            "filters": ["||ads.news.example^", "news.example##.ad-rail",
                        "news.example##+js(set-constant, a, 1)", "||cdn.ads.example/x.js$script"],
            "steps": [{ "do": "remove", "sel": "#promo" }, { "do": "unlock-scroll" }],
        }))
        .unwrap();
        let found = fingerprint(&recipe);
        assert_eq!(found.selectors, [".ad-rail", "#promo"]);
        assert_eq!(found.hosts, ["ads.news.example", "cdn.ads.example"]);
        // An extractor adds the fields it needs, not the optional ones, to the kept fingerprint.
        let recipe: Recipe = serde_json::from_value(serde_json::json!({
            "id": "forge:news.example:2", "site": "news.example", "origin": "forge",
            "version": 2, "created": "2026-11-25",
            "fingerprint": { "selectors": [".ad-rail"] },
            "reforge": { "layout": "article", "fields": {
                "title": { "sel": "h1" }, "body": { "sel": ".story" },
                "date": { "sel": "time", "optional": true } } },
        }))
        .unwrap();
        assert_eq!(fingerprint(&recipe).selectors, [".ad-rail", "h1", ".story"]);
    }
}
