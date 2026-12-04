//! Reforge, Shield's layer 5 (docs/specs/recipes.md, Reforge; shield.md; D95): a recipe's
//! extractor says where a page's title, text, images and links live; Renegade takes them out of
//! the page's HTML, sanitises them and puts them in one of its own layouts. The page and the
//! extractor are both untrusted (the model wrote the one after reading the other): what comes
//! out is only the allowed tags and attributes, with absolute `http(s)` addresses, and text
//! escaped. The page that shows it runs no script at all (its CSP), so a mistake here can cost
//! looks, not the user's data.

use ammonia::{Builder, UrlRelative};
use scraper::node::Text;
use scraper::{Html, Node, Selector};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use url::Url;

/// A reforge recipe's extractor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reforge {
    pub layout: Layout,
    pub fields: Fields,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nav: Option<Nav>,
    /// Taken out of the page before anything is extracted: what sits inside the content and is
    /// not it (a sponsored box, a newsletter form).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drop: Vec<String>,
}

/// Renegade's built-in layouts. They differ in arrangement only: every one shows the same
/// fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    Article,
    Feed,
    Video,
    Product,
    Thread,
    Generic,
}

impl Layout {
    fn name(self) -> &'static str {
        match self {
            Layout::Article => "article",
            Layout::Feed => "feed",
            Layout::Video => "video",
            Layout::Product => "product",
            Layout::Thread => "thread",
            Layout::Generic => "generic",
        }
    }
}

/// Where each part of the page is. `title` is the one a page cannot do without.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fields {
    pub title: Field,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub byline: Option<Field>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<Field>,
    /// Every match, in page order: one for an article, one per entry for a feed or a thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Field>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<Field>,
    /// The next page of the article or the list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<Field>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub sel: String,
    /// An attribute's value instead of the text (`datetime`, `content`, `href`…).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attr: Option<String>,
    /// The page is rebuilt without it when nothing matches.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
    /// For `body` and `media`: the tags kept, from [`TAGS`]; the others are dropped and their
    /// text kept. None: all of [`TAGS`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keep: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Nav {
    /// The site's own links: elements with an `href`.
    pub sel: String,
    #[serde(default = "nav_limit")]
    pub limit: usize,
}

fn nav_limit() -> usize {
    12
}

/// The tags a rebuilt page may have: text, structure, images and media. No forms, frames,
/// scripts, styles or anything that runs or sends. An embedded player's frame becomes a link to
/// it (D108, [`Player`]).
pub const TAGS: [&str; 35] = [
    "p",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "a",
    "img",
    "picture",
    "figure",
    "figcaption",
    "blockquote",
    "q",
    "cite",
    "ul",
    "ol",
    "li",
    "dl",
    "dt",
    "dd",
    "pre",
    "code",
    "table",
    "thead",
    "tbody",
    "tr",
    "th",
    "td",
    "em",
    "strong",
    "br",
    "hr",
    "video",
    "audio",
    "source",
];
/// The attributes a field may read instead of the text.
const ATTRS: [&str; 6] = ["href", "src", "datetime", "content", "title", "alt"];
const SELECTOR_MAX: usize = 500;
const DROP_MAX: usize = 20;
const NAV_MAX: usize = 30;
/// Matches of `body` and `media` taken, at most, and the HTML they may come to.
const MATCHES_MAX: usize = 200;
const HTML_MAX: usize = 2 << 20;
const TEXT_MAX: usize = 300;
/// Embedded players made links, at most.
const PLAYERS_MAX: usize = 20;
/// Where a player's link goes while the page is sanitised: a private-use character either side
/// of its number. Page text cannot reach Renegade's markup through it: a forged one becomes
/// one of the page's own player links, or stays as it is.
const MARK: char = '\u{E000}';

/// A player a rebuilt page may link (the `shield-core` pack's `recipe-limits.json`, `players`;
/// D108). An embedded frame from `host` or a subdomain becomes a link that opens it; with `embed`
/// and `open`, a frame whose path starts with `embed` opens `open` followed by the rest of the
/// path instead: the player's own page, which plays without the embedding page around it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Player {
    pub host: String,
    #[serde(default)]
    pub embed: Option<String>,
    #[serde(default)]
    pub open: Option<String>,
}

/// Where the frame at `src` plays, if one of `players` is its host; web addresses only.
fn player(players: &[Player], src: &Url) -> Option<Url> {
    let web = |url: &Url| matches!(url.scheme(), "http" | "https");
    let host = src.host_str().filter(|_| web(src))?;
    let known = |p: &&Player| {
        host == p.host || (host.strip_suffix(p.host.as_str())).is_some_and(|h| h.ends_with('.'))
    };
    let p = players.iter().find(known)?;
    let rest = (p.embed.as_deref()).and_then(|embed| src.path().strip_prefix(embed));
    let to = match (rest, &p.open) {
        (Some(rest), Some(open)) => Url::parse(&format!("{open}{rest}")).ok()?,
        _ => src.clone(),
    };
    web(&to).then_some(to)
}

fn mark(n: usize) -> String {
    format!("{MARK}{n}{MARK}")
}

/// The extractor's own checks, for the validator: selectors that parse, attributes and tags
/// from the lists, bounds.
pub(crate) fn check(reforge: &Reforge) -> Result<(), String> {
    let fields = &reforge.fields;
    let named = [
        ("title", Some(&fields.title)),
        ("byline", fields.byline.as_ref()),
        ("date", fields.date.as_ref()),
        ("body", fields.body.as_ref()),
        ("media", fields.media.as_ref()),
        ("next", fields.next.as_ref()),
    ];
    for (name, field) in named {
        let Some(field) = field else { continue };
        selector(&field.sel).map_err(|why| format!("`{name}`: {why}"))?;
        if let Some(attr) = field.attr.as_deref().filter(|a| !ATTRS.contains(a)) {
            return Err(format!("`{name}` may not read the attribute `{attr}`"));
        }
        if !field.keep.is_empty() && !matches!(name, "body" | "media") {
            return Err(format!("`{name}` is text: it keeps no tags"));
        }
        if let Some(tag) = field.keep.iter().find(|t| !TAGS.contains(&t.as_str())) {
            return Err(format!("`{name}` may not keep `<{tag}>`"));
        }
    }
    if let Some(nav) = &reforge.nav {
        selector(&nav.sel).map_err(|why| format!("`nav`: {why}"))?;
        if nav.limit == 0 || nav.limit > NAV_MAX {
            return Err(format!("`nav` takes 1 to {NAV_MAX} links"));
        }
    }
    if reforge.drop.len() > DROP_MAX {
        return Err(format!("more than {DROP_MAX} `drop` selectors"));
    }
    for sel in &reforge.drop {
        selector(sel).map_err(|why| format!("`drop`: {why}"))?;
    }
    Ok(())
}

fn selector(sel: &str) -> Result<Selector, String> {
    if sel.trim().is_empty() || sel.len() > SELECTOR_MAX {
        return Err(format!(
            "`{sel}` is empty, or longer than {SELECTOR_MAX} characters"
        ));
    }
    Selector::parse(sel).map_err(|_| format!("`{sel}` is not a plain CSS selector"))
}

/// A page rebuilt: text, and sanitised HTML.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rebuilt {
    pub layout: Layout,
    /// The original page's address: what "Show original" goes back to.
    pub url: String,
    pub title: String,
    pub byline: Option<String>,
    pub date: Option<String>,
    /// Each match of `body`, sanitised.
    pub body: Vec<String>,
    pub media: Vec<String>,
    pub next: Option<String>,
    /// The site's links: text and absolute address.
    pub nav: Vec<(String, String)>,
}

/// Why a page whose content is restricted is not rebuilt, fixed or read for a fix (D179).
pub const RESTRICTED: &str = "the page marks its content as for subscribers or signed-in users only, and Renegade does not rebuild or work around that";

/// The page says its content is not free to read: schema.org `isAccessibleForFree` false in its
/// JSON-LD, on the page or a part of it (`hasPart`), or in its microdata (D179). Access controls
/// are never bypassed: such a page is not rebuilt, and the AI writes no fix from it. The JSON-LD
/// is read as text, so JSON a parser would refuse still counts.
pub fn restricted(html: &str) -> bool {
    let page = Html::parse_document(html);
    let (Ok(json_ld), Ok(microdata)) = (
        Selector::parse(r#"script[type="application/ld+json"]"#),
        Selector::parse(r#"[itemprop="isAccessibleForFree" i][content="false" i]"#),
    ) else {
        return true;
    };
    page.select(&microdata).next().is_some()
        || page.select(&json_ld).any(|script| {
            let text: String = script.text().collect::<String>().to_lowercase();
            let text: String = text.chars().filter(|c| !c.is_whitespace()).collect();
            text.contains(r#""isaccessibleforfree":false"#)
                || text.contains(r#""isaccessibleforfree":"false""#)
        })
}

/// The page at `url` (its live HTML) rebuilt by `reforge`, or why it could not be: a field that
/// is not optional matched nothing, or the page's content is [`restricted`]. An embedded frame of one of `players` becomes a link to the
/// player; any other frame goes.
pub fn extract(
    html: &str,
    url: &str,
    reforge: &Reforge,
    players: &[Player],
) -> Result<Rebuilt, String> {
    if restricted(html) {
        return Err(RESTRICTED.to_owned());
    }
    let base = Url::parse(url).map_err(|_| "the page has no address".to_owned())?;
    let mut page = Html::parse_document(html);
    for sel in &reforge.drop {
        let sel = selector(sel)?;
        let ids: Vec<_> = page.select(&sel).map(|e| e.id()).collect();
        for id in ids {
            if let Some(mut node) = page.tree.get_mut(id) {
                node.detach();
            }
        }
    }
    // Each player's frame gives its place to a mark, the link put there once sanitised (D108).
    let frames: Vec<_> = (page.select(&selector("iframe[src]")?))
        .filter_map(|e| {
            let src = base.join(e.value().attr("src")?.trim()).ok()?;
            Some((e.id(), player(players, &src)?))
        })
        .take(PLAYERS_MAX)
        .collect();
    let mut links = Vec::new();
    for (id, to) in frames {
        if let Some(mut node) = page.tree.get_mut(id) {
            let text = mark(links.len()).as_str().into();
            node.insert_before(Node::Text(Text { text }));
            node.detach();
            let host = to.host_str().unwrap_or_default();
            let host = host.strip_prefix("www.").unwrap_or(host);
            links.push(format!(
                "<a class=\"player\" href=\"{}\" rel=\"noopener noreferrer\">Play on {}</a>",
                escape(to.as_str()),
                escape(host)
            ));
        }
    }
    let fields = &reforge.fields;
    let first = |name: &str, field: Option<&Field>| -> Result<Option<String>, String> {
        let Some(field) = field else { return Ok(None) };
        let found = page.select(&selector(&field.sel)?).find_map(|e| {
            let value = match field.attr.as_deref() {
                Some(attr) => e.value().attr(attr).map(str::to_owned),
                None => Some(e.text().collect::<String>()),
            };
            value.map(|v| cut(&v)).filter(|v| !v.is_empty())
        });
        match found {
            None if !field.optional => Err(format!("nothing on the page matches `{name}`")),
            found => Ok(found),
        }
    };
    let title = first("title", Some(&fields.title))?.unwrap_or_default();
    let byline = first("byline", fields.byline.as_ref())?;
    let date = first("date", fields.date.as_ref())?;
    let next = fields.next.as_ref().map(|f| Field {
        attr: Some(f.attr.clone().unwrap_or_else(|| "href".into())),
        ..f.clone()
    });
    let next = first("next", next.as_ref())?.and_then(|href| absolute(&base, &href));
    let all = |name: &str, field: Option<&Field>| -> Result<Vec<String>, String> {
        let Some(field) = field else {
            return Ok(Vec::new());
        };
        let clean = sanitiser(&base, &field.keep);
        let mut size = 0;
        let mut out = Vec::new();
        for e in page.select(&selector(&field.sel)?).take(MATCHES_MAX) {
            let html = e.html();
            size += html.len();
            if size > HTML_MAX {
                break;
            }
            let mut html = clean.clean(&html).to_string();
            for (n, link) in links.iter().enumerate() {
                html = html.replace(&mark(n), link);
            }
            if !html.trim().is_empty() {
                out.push(html);
            }
        }
        if out.is_empty() && !field.optional {
            return Err(format!("nothing on the page matches `{name}`"));
        }
        Ok(out)
    };
    let body = all("body", fields.body.as_ref())?;
    let media = all("media", fields.media.as_ref())?;
    let mut nav = Vec::new();
    if let Some(n) = &reforge.nav {
        for e in page.select(&selector(&n.sel)?) {
            let text = cut(&e.text().collect::<String>());
            let href = e.value().attr("href").and_then(|h| absolute(&base, h));
            if let (false, Some(href)) = (text.is_empty(), href) {
                nav.push((text, href));
            }
            if nav.len() == n.limit {
                break;
            }
        }
    }
    Ok(Rebuilt {
        layout: reforge.layout,
        url: base.to_string(),
        title,
        byline,
        date,
        body,
        media,
        next,
        nav,
    })
}

/// Whitespace collapsed, at most [`TEXT_MAX`] characters.
fn cut(text: &str) -> String {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    words.chars().take(TEXT_MAX).collect()
}

/// `href` against the page's address, if it is a web address.
fn absolute(base: &Url, href: &str) -> Option<String> {
    let url = base.join(href.trim()).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.to_string())
}

/// The sanitiser: only `keep` of [`TAGS`] (scripts and styles dropped with their content, other
/// tags dropped and their text kept), only the attributes that describe, every address made
/// absolute against the page and only `http`, `https` or `mailto`. No `id`, `class`, `style`
/// or event handler survives.
// ponytail: images that load late keep their address in `data-src` or `srcset` and show a
// placeholder in `src`; taking those over is the upgrade when real sites show empty frames.
fn sanitiser<'a>(base: &Url, keep: &'a [String]) -> Builder<'a> {
    let tags: HashSet<&str> = if keep.is_empty() {
        TAGS.into_iter().collect()
    } else {
        keep.iter().map(String::as_str).collect()
    };
    let attributes = HashMap::from([
        ("a", HashSet::from(["href"])),
        ("img", HashSet::from(["src", "alt", "width", "height"])),
        ("video", HashSet::from(["src", "poster"])),
        ("audio", HashSet::from(["src"])),
        ("source", HashSet::from(["src", "type"])),
        ("td", HashSet::from(["colspan", "rowspan"])),
        ("th", HashSet::from(["colspan", "rowspan"])),
        ("ol", HashSet::from(["start"])),
        ("q", HashSet::from(["cite"])),
        ("blockquote", HashSet::from(["cite"])),
    ]);
    let mut builder = Builder::default();
    builder
        .tags(tags)
        .generic_attributes(HashSet::from(["title", "lang"]))
        .tag_attributes(attributes)
        .set_tag_attribute_value("video", "controls", "")
        .set_tag_attribute_value("audio", "controls", "")
        .url_schemes(HashSet::from(["http", "https", "mailto"]))
        .url_relative(UrlRelative::RewriteWithBase(base.clone()))
        .link_rel(Some("noopener noreferrer"))
        .strip_comments(true);
    builder
}

/// The rebuilt page in its layout, for `renegade://reforge`: Renegade's markup around the
/// sanitised parts, every piece of text escaped. It loads three stylesheets next to it,
/// `reforge.css`, the theme's `theme.css` and the user's `user.css`, and nothing runs.
pub fn render(page: &Rebuilt) -> String {
    let text = escape;
    let mut out = String::from(
        "<!doctype html><html><head><meta charset=\"utf-8\">\
         <meta name=\"referrer\" content=\"no-referrer\">\
         <meta name=\"viewport\" content=\"width=device-width\">",
    );
    out.push_str(&format!("<title>{}</title>", text(&page.title)));
    out.push_str("<link rel=\"stylesheet\" href=\"reforge.css\">");
    out.push_str("<link rel=\"stylesheet\" href=\"theme.css\">");
    out.push_str("<link rel=\"stylesheet\" href=\"user.css\"></head>");
    out.push_str(&format!(
        "<body class=\"{}\"><header class=\"banner\"><span>Rebuilt view</span> · \
         <a href=\"{}\">Show original</a><small>Comments, sign-in and checkout are on the \
         original page.</small></header>",
        page.layout.name(),
        text(&page.url),
    ));
    if !page.nav.is_empty() {
        out.push_str("<nav>");
        for (label, href) in &page.nav {
            out.push_str(&format!("<a href=\"{}\">{}</a>", text(href), text(label)));
        }
        out.push_str("</nav>");
    }
    out.push_str(&format!("<main><h1>{}</h1>", text(&page.title)));
    let meta: Vec<String> = [&page.byline, &page.date]
        .into_iter()
        .flatten()
        .map(|m| text(m))
        .collect();
    if !meta.is_empty() {
        out.push_str(&format!("<p class=\"meta\">{}</p>", meta.join(" · ")));
    }
    for media in &page.media {
        out.push_str(&format!("<div class=\"media\">{media}</div>"));
    }
    for part in &page.body {
        out.push_str(&format!("<section>{part}</section>"));
    }
    if let Some(next) = &page.next {
        out.push_str(&format!(
            "<p class=\"next\"><a href=\"{}\">Next page</a></p>",
            text(next)
        ));
    }
    out.push_str("</main></body></html>");
    out
}

/// Text for HTML, in content or in a quoted attribute.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn fixture(name: &str) -> String {
        let path = format!(
            "{}/../../tests/fixtures/reforge/{name}",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::read_to_string(path).unwrap()
    }

    fn article() -> Reforge {
        serde_json::from_str(&fixture("article.json")).unwrap()
    }

    /// The players of the `shield-core` pack's seed.
    fn players() -> Vec<Player> {
        let path = format!(
            "{}/../../packs/shield-core/recipe-limits.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let limits = crate::Limits::from_json(&std::fs::read_to_string(path).unwrap());
        limits.unwrap().players
    }

    #[test]
    fn an_article_is_rebuilt_with_its_title_text_and_images() {
        let html = fixture("article.html");
        let page = extract(
            &html,
            "https://news.example/world/story?id=7",
            &article(),
            &players(),
        );
        let page = page.unwrap();
        assert_eq!(page.title, "Rivers return to the valley");
        assert_eq!(page.byline.as_deref(), Some("By A. Writer"));
        assert_eq!(page.date.as_deref(), Some("2026-11-20"));
        assert_eq!(
            page.next.as_deref(),
            Some("https://news.example/world/story?id=7&page=2")
        );
        assert_eq!(
            page.nav,
            [
                ("World".into(), "https://news.example/world/".into()),
                ("Science".into(), "https://news.example/science/".into()),
            ]
        );
        let body = page.body.join("");
        assert!(body.contains("<p>The first paragraph"));
        assert!(
            body.contains("<img alt=\"The river\" src=\"https://img.news.example/river.jpg\">")
        );
        assert!(
            body.contains("<a href=\"https://news.example/maps\" rel=\"noopener noreferrer\">")
        );
        // The embedded players of the pack's hosts, as links to their own pages (D108); the
        // video's sources, absolute.
        assert!(body.contains(
            "<a class=\"player\" href=\"https://www.youtube.com/watch?v=abc123\" rel=\"noopener noreferrer\">Play on youtube.com</a>"
        ), "{body}");
        assert!(body.contains("href=\"https://vimeo.com/42\""), "{body}");
        assert!(body.contains(
            "<video poster=\"https://news.example/clip.jpg\" controls=\"\"><source src=\"https://news.example/clip.mp4\" type=\"video/mp4\"><source></video>"
        ), "{body}");
        // The sponsored box (`drop`), and everything that runs, styles or sends: the frame of a
        // host that is not a player (video.example) too.
        for gone in [
            "Sponsored",
            "Sign up",
            "script",
            "onerror",
            "onclick",
            "onload",
            "onplay",
            "autoplay",
            "javascript:",
            "style",
            "class=\"content\"",
            "class=\"inline\"",
            "iframe",
            "video.example",
            "cannot show frames",
            "<form",
            "data:",
        ] {
            assert!(!body.contains(gone), "{gone} in {body}");
        }
        let shown = render(&page);
        assert!(shown.contains("<h1>Rivers return to the valley</h1>"));
        assert!(
            shown.contains("<a href=\"https://news.example/world/story?id=7\">Show original</a>")
        );
        assert!(shown.contains("<body class=\"article\">"));
    }

    #[test]
    fn only_a_packs_players_become_links_and_a_forged_mark_stays_text() {
        let players = players();
        let to = |src: &str| player(&players, &Url::parse(src).unwrap()).map(String::from);
        // A subdomain of a host, the path's rest after `embed`, the query left behind.
        assert_eq!(
            to("https://m.youtube.com/embed/x?t=1").as_deref(),
            Some("https://www.youtube.com/watch?v=x")
        );
        // A path outside `embed`, or a host with no `open`: the frame's own address.
        assert_eq!(
            to("https://www.youtube.com/live/x").as_deref(),
            Some("https://www.youtube.com/live/x")
        );
        assert_eq!(
            to("https://w.soundcloud.com/player/?url=x").as_deref(),
            Some("https://w.soundcloud.com/player/?url=x")
        );
        // Not a player: an ad frame, a host that only ends like one, another scheme.
        for src in [
            "https://ads.example/frame",
            "https://notyoutube.com/embed/x",
            "https://youtube.com.evil.example/embed/x",
            "ftp://youtube.com/embed/x",
        ] {
            assert_eq!(to(src), None, "{src}");
        }
        let reforge: Reforge = serde_json::from_value(serde_json::json!({
            "layout": "video",
            "fields": { "title": { "sel": "h1" }, "media": { "sel": ".player" } }
        }))
        .unwrap();
        let html = "<h1>T</h1><div class=\"player\">\u{E000}0\u{E000}<iframe src=\"https://www.youtube.com/embed/v1\"></iframe>\u{E000}7\u{E000}</div>";
        let page = extract(html, "https://x.example/", &reforge, &players).unwrap();
        let link = "<a class=\"player\" href=\"https://www.youtube.com/watch?v=v1\" rel=\"noopener noreferrer\">Play on youtube.com</a>";
        assert_eq!(page.media, [format!("{link}{link}\u{E000}7\u{E000}")]);
        // Without players, the frame is dropped, as any other.
        let page = extract(html, "https://x.example/", &reforge, &[]).unwrap();
        assert!(!page.media[0].contains("<a"), "{:?}", page.media);
    }

    #[test]
    fn the_page_text_cannot_break_out_of_renegades_markup() {
        let html = r#"<h1>"><script>alert(1)</script></h1><a class="n" href="javascript:alert(1)">x</a>
            <a class="n" href="/ok">&quot;&gt;&lt;img src=x onerror=alert(1)&gt;</a><div class="b"><svg onload="x()"><p>Hi</p></svg></div>"#;
        let reforge: Reforge = serde_json::from_value(serde_json::json!({
            "layout": "feed",
            "fields": { "title": { "sel": "h1" }, "body": { "sel": ".b" } },
            "nav": { "sel": "a.n" }
        }))
        .unwrap();
        let page = extract(html, "https://x.example/", &reforge, &[]).unwrap();
        assert_eq!(
            page.nav,
            [(
                "\"><img src=x onerror=alert(1)>".into(),
                "https://x.example/ok".into()
            )]
        );
        let shown = render(&page);
        assert!(!shown.contains("<script") && !shown.contains("<img src=x"));
        assert!(!shown.contains("onload") && !shown.contains("javascript:"));
    }

    #[test]
    fn a_missing_field_is_named_unless_optional() {
        let reforge: Reforge = serde_json::from_value(serde_json::json!({
            "layout": "article",
            "fields": { "title": { "sel": "h1" }, "body": { "sel": "article" },
                        "byline": { "sel": ".by", "optional": true } }
        }))
        .unwrap();
        let why = extract("<h1>T</h1>", "https://x.example/", &reforge, &[]).unwrap_err();
        assert_eq!(why, "nothing on the page matches `body`");
        let page = extract(
            "<h1>T</h1><article>A</article>",
            "https://x.example/",
            &reforge,
            &[],
        );
        assert_eq!(page.unwrap().byline, None);
    }

    #[test]
    fn a_page_whose_content_is_restricted_is_never_rebuilt() {
        let reforge: Reforge = serde_json::from_value(serde_json::json!({
            "layout": "article",
            "fields": { "title": { "sel": "h1" }, "body": { "sel": "article" } }
        }))
        .unwrap();
        let body = "<h1>T</h1><article>The whole article, sent with the page.</article>";
        let ld =
            |json: &str| format!(r#"<script type="application/ld+json">{json}</script>{body}"#);
        for page in [
            // On the page, as a string, and in a part of it.
            ld(r#"{"@type": "NewsArticle", "isAccessibleForFree": false}"#),
            ld(r#"{"@type":"NewsArticle","isAccessibleForFree":"False"}"#),
            ld(
                r#"{"@graph": [{"@type": "NewsArticle", "hasPart": {"@type": "WebPageElement",
                "isAccessibleForFree": false, "cssSelector": ".paid"}}]}"#,
            ),
            // JSON a parser would refuse still counts.
            ld(r#"{"isAccessibleForFree" : false,}"#),
            format!(r#"<meta itemprop="isAccessibleForFree" content="False">{body}"#),
        ] {
            assert!(restricted(&page), "{page}");
            let why = extract(&page, "https://x.example/", &reforge, &[]).unwrap_err();
            assert_eq!(why, RESTRICTED);
        }
        // Free content, or none of it said: rebuilt.
        let free = ld(r#"{"@type": "NewsArticle", "isAccessibleForFree": true}"#);
        assert!(!restricted(&free) && !restricted(body));
        assert!(extract(&free, "https://x.example/", &reforge, &[]).is_ok());
    }

    #[test]
    fn the_validator_checks_the_extractor() {
        let refused = |reforge: serde_json::Value| {
            let reforge: Reforge = serde_json::from_value(reforge).unwrap();
            check(&reforge).unwrap_err()
        };
        assert!(check(&article()).is_ok());
        let why = refused(serde_json::json!({ "layout": "article",
            "fields": { "title": { "sel": "h1:has-text(x)" } } }));
        assert!(why.contains("not a plain CSS selector"), "{why}");
        let why = refused(serde_json::json!({ "layout": "article",
            "fields": { "title": { "sel": "h1", "attr": "onclick" } } }));
        assert!(why.contains("`onclick`"), "{why}");
        let why = refused(serde_json::json!({ "layout": "article",
            "fields": { "title": { "sel": "h1" }, "body": { "sel": "p", "keep": ["script"] } } }));
        assert!(why.contains("<script>"), "{why}");
        let why = refused(serde_json::json!({ "layout": "article",
            "fields": { "title": { "sel": "h1", "keep": ["p"] } } }));
        assert!(why.contains("keeps no tags"), "{why}");
        let why = refused(serde_json::json!({ "layout": "article",
            "fields": { "title": { "sel": "h1" } }, "nav": { "sel": "a", "limit": 31 } }));
        assert!(why.contains("1 to 30"), "{why}");
        for unknown in [
            serde_json::json!({ "layout": "comic", "fields": { "title": { "sel": "h1" } } }),
            serde_json::json!({ "layout": "article", "fields": { "title": { "sel": "h1" }, "ads": { "sel": "x" } } }),
            serde_json::json!({ "layout": "article", "fields": {} }),
        ] {
            assert!(serde_json::from_value::<Reforge>(unknown).is_err());
        }
    }
}
