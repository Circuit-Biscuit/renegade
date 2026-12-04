//! What `renegade://` serves: the shell UI from `ui/`, and the public pages a tab may show. The
//! files are built into the binary.

use renegade_engine::PageResponse;
use std::fmt::Write;

/// The hosts a tab may load. Every other host, `shell` first, is for the shell alone.
pub const PUBLIC_HOSTS: &[&str] = &[
    "newtab",
    "test",
    "settings",
    "welcome",
    "reforge",
    "downloads",
    "licences",
];
pub const SHELL_URL: &str = "renegade://shell/";
pub const NEW_TAB_URL: &str = "renegade://newtab/";
pub const SETTINGS_URL: &str = "renegade://settings/";
pub const WELCOME_URL: &str = "renegade://welcome/";
pub const DOWNLOADS_URL: &str = "renegade://downloads/";

macro_rules! ui {
    ($path:literal) => {
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../ui/", $path))
    };
}

/// A rebuilt page (Reforge, D96): the site's images and media over `https`, Renegade's
/// stylesheet, and nothing that runs, frames, submits or sends a referrer.
pub const REFORGE_CSP: &str = "default-src 'none'; style-src 'self'; img-src https: data:; \
    media-src https:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

const HTML: &str = "text/html";
const CSS: &str = "text/css";
const JS: &str = "text/javascript";

/// The look of the shell and the `renegade://` pages, Settings › General › Theme (D114).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    Dark,
    Light,
    /// Light when the system asks for light (`prefers-color-scheme`), else dark.
    System,
}

impl Theme {
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "dark" => Some(Self::Dark),
            "light" => Some(Self::Light),
            "system" => Some(Self::System),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::System => "system",
        }
    }

    /// `/theme.css`, linked by every page after its own stylesheet: nothing for dark (the
    /// tokens' own values), the light tokens, or the light tokens when the system is light.
    pub fn css(self) -> PageResponse {
        let light = include_str!("../../../ui/light.css");
        let css = match self {
            Self::Dark => String::new(),
            Self::Light => light.to_owned(),
            Self::System => format!("@media (prefers-color-scheme: light) {{\n{light}}}\n"),
        };
        ok(CSS, css.into_bytes())
    }
}

/// `/user.css`, linked by every page after `theme.css`: the user's own stylesheet, read from
/// `file` at each request (so a reload shows an edit), or nothing when there is no file or the
/// start is a safe-mode one (`file` is `None`).
pub fn user_css(file: Option<&std::path::Path>) -> PageResponse {
    ok(
        CSS,
        file.and_then(|f| std::fs::read(f).ok()).unwrap_or_default(),
    )
}

/// Run in each `renegade://` page and the shell when the theme or the user stylesheet changes:
/// links `theme.css` and `user.css` again, at a new address so nothing cached answers, and drops
/// each old link once its new one loaded (no flash between). Not an `@import`: Chromium loses a
/// page's sheets when a nested import is swapped through the CSSOM.
pub const STYLE_RELOAD: &str = r#"for (const old of document.querySelectorAll('link[href^="theme.css"], link[href^="user.css"]')) {
  const link = old.cloneNode();
  link.setAttribute('href', `${old.getAttribute('href').split('?')[0]}?${Date.now()}`);
  link.addEventListener('load', () => old.remove());
  old.after(link);
}"#;

/// `(host, path)` of a `renegade://` URL, without its query and fragment.
pub fn split(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("renegade://")?;
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    Some(match rest.find('/') {
        Some(slash) => (&rest[..slash], &rest[slash..]),
        None => (rest, "/"),
    })
}

/// Whether `url` is the page of `host` itself (`renegade://host/`), not another address there.
pub fn is_page(url: &str, host: &str) -> bool {
    split(url) == Some((host, "/"))
}

/// The page or file at `host` and `path`, if there is one.
pub fn file(host: &str, path: &str) -> Option<PageResponse> {
    let (mime, body): (&str, &[u8]) = match (host, path) {
        ("shell", "/") => (HTML, ui!("index.html")),
        ("shell", "/shell.css") => (CSS, ui!("shell.css")),
        ("shell", "/shell.js") => (JS, ui!("shell.js")),
        ("shell", "/list.html") => (HTML, ui!("list.html")),
        ("shell", "/list.css") => (CSS, ui!("list.css")),
        ("shell", "/list.js") => (JS, ui!("list.js")),
        ("shell", "/panel.html") => (HTML, ui!("panel.html")),
        ("shell", "/panel.css") => (CSS, ui!("panel.css")),
        ("shell", "/panel.js") => (JS, ui!("panel.js")),
        ("shell", "/pane.css") => (CSS, ui!("pane.css")),
        ("newtab", "/") => (HTML, ui!("pages/newtab.html")),
        ("newtab", "/newtab.js") => (JS, ui!("pages/newtab.js")),
        ("test", "/") => return Some(ok(HTML, test_page().into_bytes())),
        ("test", "/opened") => (HTML, ui!("pages/opened.html")),
        ("test", "/everyday") => (HTML, ui!("pages/everyday.html")),
        ("test", "/everyday.js") => (JS, ui!("pages/everyday.js")),
        ("test", "/picture.svg") => ("image/svg+xml", ui!("pages/picture.svg")),
        ("test", "/video.webm") => ("video/webm", ui!("pages/video.webm")),
        ("test", "/sample.txt") => {
            let body = b"Downloaded from renegade://test.\r\n".to_vec();
            return Some(download("renegade-sample.txt", "text/plain", body, false));
        }
        ("test", "/slow.bin") => {
            let body = vec![0x5a; 6 * 1024 * 1024];
            return Some(download(
                "renegade-slow.bin",
                "application/octet-stream",
                body,
                true,
            ));
        }
        ("reforge", "/reforge.css") => (CSS, ui!("pages/reforge.css")),
        ("settings", "/") => (HTML, ui!("pages/settings.html")),
        ("downloads", "/") => (HTML, ui!("pages/downloads.html")),
        ("downloads", "/downloads.js") => (JS, ui!("pages/downloads.js")),
        ("welcome", "/") => (HTML, ui!("pages/welcome.html")),
        ("welcome", "/welcome.js") => (JS, ui!("pages/welcome.js")),
        ("settings" | "welcome", "/choice.js") => (JS, ui!("pages/choice.js")),
        ("settings" | "welcome", "/ai.js") => (JS, ui!("pages/ai.js")),
        ("settings" | "welcome", "/import.js") => (JS, ui!("pages/import.js")),
        ("settings", "/settings.js") => (JS, ui!("pages/settings.js")),
        ("shell" | "settings", "/symbols.json") => ("application/json", ui!("pages/symbols.json")),
        ("settings", "/extensions.js") => (JS, ui!("pages/extensions.js")),
        ("settings", "/updates.js") => (JS, ui!("pages/updates.js")),
        ("newtab" | "test" | "settings" | "welcome" | "downloads" | "licences", "/page.css") => {
            (CSS, ui!("pages/page.css"))
        }
        (
            "shell" | "newtab" | "test" | "settings" | "welcome" | "downloads" | "licences",
            "/base.css",
        ) => (CSS, ui!("base.css")),
        // Renegade's mark (D124): the pages' favicon, the welcome page, a renegade:// tab's tile.
        (
            "shell" | "newtab" | "test" | "settings" | "welcome" | "downloads" | "licences",
            "/logo.svg",
        ) => ("image/svg+xml", ui!("logo.svg")),
        _ => return None,
    };
    Some(ok(mime, body.to_vec()))
}

/// About › Licences (D179), `renegade://licences/`: Renegade's third-party notices
/// (`THIRD-PARTY-NOTICES.md`, built in), as text, with links to the two files a release carries
/// beside `renegade.exe`: Chromium's credits and the Rust crates' licences.
pub fn licences() -> PageResponse {
    let notices = include_str!("../../../THIRD-PARTY-NOTICES.md")
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let html = format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><title>Licences</title>         <link rel=\"icon\" href=\"logo.svg\"><link rel=\"stylesheet\" href=\"base.css\">         <link rel=\"stylesheet\" href=\"page.css\"><link rel=\"stylesheet\" href=\"theme.css\">         <link rel=\"stylesheet\" href=\"user.css\"><main><h1>Licences</h1>         <p><a href=\"chromium\">Chromium's credits</a> · <a href=\"rust\">The Rust crates' licences</a></p>         <pre style=\"white-space: pre-wrap\">{notices}</pre></main></html>"
    );
    ok(HTML, html.into_bytes())
}

/// A notice file a release carries beside `renegade.exe` (`CREDITS.html`, `third-party-rust.txt`),
/// for `renegade://licences/chromium` and `/rust`; `None` in a build that has none.
pub fn licence_file(path: &str) -> Option<PageResponse> {
    let (name, mime) = match path {
        "/chromium" => ("CREDITS.html", HTML),
        "/rust" => ("third-party-rust.txt", "text/plain"),
        _ => return None,
    };
    let file = std::env::current_exe().ok()?.with_file_name(name);
    Some(ok(mime, std::fs::read(file).ok()?))
}

/// The shell's on-device translator (D177): a worker that runs Bergamot's WebAssembly, which
/// the pages' default policy forbids.
pub fn translate_worker() -> PageResponse {
    PageResponse {
        csp: Some("default-src 'self'; script-src 'self' 'wasm-unsafe-eval'"),
        ..ok(JS, ui!("translate-worker.js").to_vec())
    }
}

/// A file the engine downloads; `trickle` sends it slowly, for watching it and cancelling it.
fn download(name: &str, mime: &str, body: Vec<u8>, trickle: bool) -> PageResponse {
    PageResponse {
        trickle,
        download_name: Some(name.into()),
        ..ok(mime, body)
    }
}

pub fn ok(mime: &str, body: Vec<u8>) -> PageResponse {
    PageResponse {
        status: 200,
        mime: mime.into(),
        body,
        ..Default::default()
    }
}

pub fn status(status: u16) -> PageResponse {
    PageResponse {
        status,
        mime: "text/plain".into(),
        body: status.to_string().into_bytes(),
        ..Default::default()
    }
}

/// The hand-check page, with a link to the probe page: a `data:` page, so an ordinary web page
/// as far as the engine is concerned, that tries to reach `renegade://`.
fn test_page() -> String {
    let probe = include_str!("../../../ui/pages/probe.html");
    let mut url = String::from("data:text/html;charset=utf-8,");
    for byte in probe.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            url.push(char::from(byte));
        } else {
            let _ = write!(url, "%{byte:02X}");
        }
    }
    include_str!("../../../ui/pages/test.html").replace("PROBE_URL", &url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_split_into_host_and_path() {
        assert_eq!(split("renegade://shell/"), Some(("shell", "/")));
        assert_eq!(split("renegade://shell"), Some(("shell", "/")));
        assert_eq!(
            split("renegade://shell/rpc/go?x=1#y"),
            Some(("shell", "/rpc/go"))
        );
        assert_eq!(split("https://shell/"), None);
        assert!(is_page("renegade://settings/", "settings"));
        assert!(is_page("renegade://settings", "settings"));
        assert!(!is_page("renegade://settings/rpc/get", "settings"));
        assert!(!is_page("renegade://welcome/", "settings"));
    }

    /// Every symbol the picker offers (D161) is one a persona may have.
    #[test]
    fn the_pickers_symbols_are_all_valid() {
        let sets: std::collections::BTreeMap<String, Vec<String>> =
            serde_json::from_slice(ui!("pages/symbols.json")).unwrap();
        for symbol in sets.values().flatten() {
            assert!(renegade_personas::valid_symbol(symbol), "{symbol}");
        }
    }

    #[test]
    fn the_licences_page_names_what_renegade_is_built_with() {
        let page = String::from_utf8(licences().body).unwrap_or_default();
        for name in [
            "Chromium",
            "uBlock Origin",
            "autoconsent",
            "EasyList",
            "SponsorBlock",
        ] {
            assert!(page.contains(name), "{name}");
        }
        // The notices are text in the page, never markup.
        assert!(
            page.contains("&lt;") || !include_str!("../../../THIRD-PARTY-NOTICES.md").contains('<')
        );
        assert!(PUBLIC_HOSTS.contains(&"licences") && licence_file("/other").is_none());
    }

    #[test]
    fn every_page_is_there() {
        for (host, path) in [
            ("shell", "/"),
            ("shell", "/shell.js"),
            ("shell", "/panel.html"),
            ("shell", "/pane.css"),
            ("newtab", "/"),
            ("newtab", "/page.css"),
            ("newtab", "/newtab.js"),
            ("shell", "/base.css"),
            ("settings", "/base.css"),
            ("test", "/opened"),
            ("shell", "/logo.svg"),
            ("welcome", "/logo.svg"),
            ("welcome", "/import.js"),
            ("welcome", "/welcome.js"),
            ("downloads", "/"),
            ("downloads", "/downloads.js"),
            ("downloads", "/page.css"),
        ] {
            assert_eq!(
                file(host, path).map(|r| r.status),
                Some(200),
                "{host}{path}"
            );
        }
        let test = String::from_utf8(file("test", "/").unwrap().body).unwrap();
        assert!(test.contains("data:text/html") && !test.contains("PROBE_URL"));
        assert!(file("test", "/shell.js").is_none());
        assert!(file("evil", "/").is_none());
    }
}
