//! Tracking protection that Shield decides per request (docs/specs/shield.md, "Tracking
//! protection"): redirect trackers unwrapped, cross-site referrers trimmed to the origin, tracking
//! pixels found by what they send back. The
//! parameter stripping is the filter lists' `$removeparam` with the `shield-core` pack's own
//! `params.txt` ([`crate::Shield::check`]); what the engine does by itself (third-party cookies,
//! DNT, `ping`, the ad-tech APIs, WebRTC) is in `renegade-engine-cef`.

use crate::{Error, is_http, site};
use renegade_engine::{Request, ResourceKind};
use url::Url;

/// A redirect tracker of the `shield-core` pack's `unwrap.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unwrap {
    /// Host and path, exact: `www.google.com/url`.
    at: String,
    /// The parameters that may hold the destination, the first present wins; none: the whole
    /// query is the destination.
    params: Vec<String>,
}

/// The redirect trackers in `unwrap.json`, checked.
pub fn unwraps(text: &str) -> Result<Vec<Unwrap>, Error> {
    let pack: serde_json::Value =
        serde_json::from_str(text).map_err(|_| Error::Pack("unwrap.json is not JSON"))?;
    let list = pack["redirects"]
        .as_array()
        .ok_or(Error::Pack("unwrap.json: no redirects"))?;
    let unwraps: Option<Vec<Unwrap>> = list
        .iter()
        .map(|entry| {
            let at = entry["at"]
                .as_str()
                .filter(|at| at.contains('/') && !at.contains("://"))?;
            let params = entry["params"].as_array()?.iter();
            let params: Option<Vec<String>> =
                params.map(|p| p.as_str().map(str::to_owned)).collect();
            Some(Unwrap {
                at: at.to_ascii_lowercase(),
                params: params?,
            })
        })
        .collect();
    unwraps.ok_or(Error::Pack(
        "unwrap.json: an entry is not { at: host/path, params: [names] }",
    ))
}

/// Where a redirect tracker at `url` would send it: an `http` or `https` address.
pub fn unwrap(unwraps: &[Unwrap], url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    let at = format!("{}{}", parsed.host_str()?, parsed.path());
    let tracker = unwraps.iter().find(|u| u.at == at)?;
    let destination = match tracker.params.is_empty() {
        true => percent_decoded(parsed.query()?),
        false => {
            let pairs: Vec<(String, String)> = parsed.query_pairs().into_owned().collect();
            let found = tracker
                .params
                .iter()
                .find_map(|name| pairs.iter().find(|(k, _)| k == name));
            found?.1.clone()
        }
    };
    let destination = Url::parse(&destination).ok()?;
    matches!(destination.scheme(), "http" | "https").then(|| destination.to_string())
}

fn percent_decoded(query: &str) -> String {
    url::form_urlencoded::parse(format!("x={query}").as_bytes())
        .next()
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default()
}

/// The referrer to send instead of `referrer` (a page's whole address, about to go to another
/// origin) with a request for `url`: the page's origin, when `url` is on another site. Within a
/// site the address may go, as Chromium's default policy lets it within an origin.
pub fn trimmed_referrer(referrer: &str, url: &str) -> Option<String> {
    if !is_http(referrer) || site(referrer) == site(url) {
        return None;
    }
    let origin = Url::parse(referrer).ok()?.origin().ascii_serialization();
    let trimmed = format!("{origin}/");
    (trimmed != referrer).then_some(trimmed)
}

/// The most bytes a tracking pixel sends back: a 1×1 GIF is 35 to 43, a 1×1 PNG under 100.
/// ponytail: by size, not by the image's dimensions, which would mean holding every body; a
/// one-coloured icon can be this small, and refusing it leaves a few blank pixels.
const PIXEL_MAX: i64 = 100;

/// Whether `request` is measured for the pixel heuristic: an image from another site than the
/// page's, with a query (a pixel reports through its parameters; a spacer has none).
pub(crate) fn may_be_pixel(request: &Request, third_party: bool) -> bool {
    let query = Url::parse(&request.url)
        .ok()
        .and_then(|url| url.query().map(str::to_owned));
    request.kind == ResourceKind::Image && third_party && query.is_some_and(|q| !q.is_empty())
}

/// The 1×1 image heuristic: an image from another site, with a query, that came back as a few
/// bytes of image is a tracking pixel. The rule that refuses it on the page's site from the
/// next load (`||px.example/p.gif^$image,domain=news.example`), for Shield's automatic recipe;
/// `None` for anything else, or an address the filter syntax cannot say exactly.
pub fn pixel(request: &Request, mime: &str, bytes: i64) -> Option<String> {
    let page = match request.page.is_empty() {
        true => &request.source,
        false => &request.page,
    };
    let page_site = site(page)?;
    let tiny = (1..=PIXEL_MAX).contains(&bytes) && mime.starts_with("image/");
    if !tiny || !may_be_pixel(request, site(&request.url)? != page_site) {
        return None;
    }
    let address = crate::reinsert::address(&request.url)?;
    Some(format!("{address}$image,domain={page_site}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tiny_image_from_another_site_with_a_query_is_a_pixel() {
        let image = |url: &str| Request {
            url: url.into(),
            page: "https://www.news.example/story".into(),
            kind: ResourceKind::Image,
            ..Request::default()
        };
        let pixel_at = "https://px.tracker.example/p.gif?id=42&ev=view";
        assert_eq!(
            pixel(&image(pixel_at), "image/gif", 43).as_deref(),
            Some("||px.tracker.example/p.gif^$image,domain=news.example")
        );
        assert!(pixel(&image(pixel_at), "image/png", 68).is_some());
        // Bigger, not an image, nothing received (a cached copy may report none).
        assert_eq!(pixel(&image(pixel_at), "image/gif", 2048), None);
        assert_eq!(pixel(&image(pixel_at), "text/html", 40), None);
        assert_eq!(pixel(&image(pixel_at), "image/gif", 0), None);
        // The site's own, or with no query (a spacer).
        assert_eq!(
            pixel(
                &image("https://cdn.news.example/p.gif?id=1"),
                "image/gif",
                43
            ),
            None
        );
        assert_eq!(
            pixel(
                &image("https://cdn.other.example/spacer.gif"),
                "image/gif",
                43
            ),
            None
        );
        // Not an image request.
        let script = Request {
            kind: ResourceKind::Script,
            ..image(pixel_at)
        };
        assert_eq!(pixel(&script, "image/gif", 43), None);
        // A port is said with `^*`.
        assert_eq!(
            pixel(
                &image("http://px.tracker.example:8080/p.gif?id=1"),
                "image/gif",
                43
            )
            .as_deref(),
            Some("||px.tracker.example^*/p.gif^$image,domain=news.example")
        );
    }

    #[test]
    fn redirect_trackers_lead_straight_to_where_they_send() {
        let shipped = unwraps(include_str!("../../../packs/shield-core/unwrap.json")).unwrap();
        let to = |url: &str| unwrap(&shipped, url);
        assert_eq!(
            to("https://www.google.com/url?sa=t&q=https%3A%2F%2Fnews.example%2Fa%3Fx%3D1&usg=AOv"),
            Some("https://news.example/a?x=1".into())
        );
        assert_eq!(
            to("https://l.facebook.com/l.php?u=https%3A%2F%2Fshop.example%2F&h=AT0"),
            Some("https://shop.example/".into())
        );
        // The whole query, where no parameter is named.
        assert_eq!(
            to("https://href.li/?https://blog.example/post"),
            Some("https://blog.example/post".into())
        );
        // Not a tracker, another path, no destination, or one that is not a web address.
        assert_eq!(to("https://news.example/url?q=https://a.example/"), None);
        assert_eq!(
            to("https://www.google.com/search?q=https://a.example/"),
            None
        );
        assert_eq!(to("https://www.google.com/url?sa=t"), None);
        assert_eq!(to("https://www.google.com/url?q=javascript:alert(1)"), None);
        assert_eq!(to("https://www.google.com/url?q=file:///C:/x"), None);
        assert!(unwraps(r#"{"redirects": [{"at": "https://x.example/", "params": []}]}"#).is_err());
        assert!(unwraps(r#"{"redirects": [{"at": "x.example/", "params": [1]}]}"#).is_err());
    }

    #[test]
    fn a_referrer_going_to_another_site_keeps_only_its_origin() {
        let page = "https://news.example/2026/story?id=7";
        assert_eq!(
            trimmed_referrer(page, "https://ads.example/pixel"),
            Some("https://news.example/".into())
        );
        assert_eq!(
            trimmed_referrer(page, "https://cdn.news.example/app.js"),
            None
        );
        assert_eq!(
            trimmed_referrer("https://news.example/", "https://ads.example/"),
            None
        );
        assert_eq!(
            trimmed_referrer("http://news.example:8080/a", "https://other.example/"),
            Some("http://news.example:8080/".into())
        );
        assert_eq!(trimmed_referrer("", "https://ads.example/"), None);
    }
}
