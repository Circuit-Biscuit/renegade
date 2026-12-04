//! S7: media on the stock CEF build. A local page plays a two-second clip in each codec
//! (`fixtures/media`, made with ffmpeg) and asks the browser what it supports
//! (`canPlayType`, Media Source, media capabilities, WebCodecs, key systems). Then
//! `chrome://components` (where Widevine would come from) and, with `--sites`, a few public
//! video sites, where each `<video>` is checked after fifteen seconds. `--widevine` asks the
//! component updater for the Widevine CDM (a request to Google), waits, and checks DRM again.

use crate::{
    Pane, Spike, after, arg, cdp, cs, open_window,
    server::{self, Req, Resp},
};
use cef::*;
use std::cell::RefCell;

const PORT: u16 = 47817;

/// Public pages with a video that starts by itself. Data for a spike, not product code.
const SITES: &[&str] = &[
    "https://www.youtube.com/watch?v=aqz-KE-bpKQ",
    "https://vimeo.com/1084537",
    "https://www.twitch.tv/",
    "https://www.ted.com/talks/ken_robinson_do_schools_kill_creativity",
];

thread_local! {
    static NEXT_SITE: RefCell<usize> = const { RefCell::new(0) };
    /// Set when a site is loaded; the next load end starts the check.
    static ARMED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// --widevine: 0 before asking the component updater, 1 after.
    static WIDEVINE_PASS: RefCell<u8> = const { RefCell::new(0) };
}

pub fn command_line(command_line: &mut CommandLine) {
    // Sites may start video without a click, as they would after the user's first click.
    command_line.append_switch_with_value(
        Some(&cs("autoplay-policy")),
        Some(&cs("no-user-gesture-required")),
    );
}

pub fn start() {
    server::serve(PORT, serve);
    open_window(
        "Renegade spike S7: media",
        Spike::S7,
        vec![Pane::new("s7", &format!("http://127.0.0.1:{PORT}/s7.html"))],
    );
}

pub fn on_created(browser: &Browser, _tag: &str) {
    cdp::attach(browser);
    // The consent wall YouTube shows in the EU, answered "reject all" in advance, as Cookie
    // Monster plans to (shield.md, pre-answer). Without it the video never starts.
    let manager = browser
        .host()
        .and_then(|h| h.request_context())
        .and_then(|c| c.cookie_manager(None));
    if let Some(manager) = manager {
        let cookie = Cookie {
            name: cs("SOCS"),
            value: cs("CAI"),
            domain: cs(".youtube.com"),
            path: cs("/"),
            secure: 1,
            ..Default::default()
        };
        manager.set_cookie(Some(&cs("https://www.youtube.com/")), Some(&cookie), None);
    }
}

pub fn on_load_end(browser: &Browser, _tag: &str, url: &str) {
    let browser = browser.clone();
    if url.contains("/s7.html") {
        // The local page reports by itself; then the components page.
        if WIDEVINE_PASS.with(|p| *p.borrow()) < 2 {
            after(32000, move || load(&browser, "chrome://components"));
        }
    } else if url.starts_with("chrome://components") {
        let b = browser.clone();
        after(2000, move || {
            cdp::eval(&b, COMPONENTS_JS, |text| {
                println!("[s7] chrome://components: {}", text.as_str().unwrap_or("?"))
            });
            let pass = WIDEVINE_PASS.with(|p| *p.borrow());
            if arg("widevine").is_some() && pass == 0 {
                // Ask the component updater for the Widevine CDM now, as the page's own
                // "Check for update" button does, then look again and retry the DRM check.
                WIDEVINE_PASS.with(|p| *p.borrow_mut() = 1);
                cdp::eval(&b, CHECK_WIDEVINE_JS, |r| {
                    println!("[s7] asked the component updater for Widevine: {r}")
                });
                let again = browser.clone();
                after(60000, move || load(&again, "chrome://components"));
                return;
            }
            if arg("widevine").is_some() && pass == 1 {
                WIDEVINE_PASS.with(|p| *p.borrow_mut() = 2);
                let page = format!("http://127.0.0.1:{PORT}/s7.html");
                after(1000, move || load(&browser, &page));
                return;
            }
            if arg("sites").is_some() {
                after(1000, move || next_site(&browser));
            } else {
                println!("[s7] done (add --sites to visit video sites)");
            }
        });
    } else if ARMED.with(|a| a.replace(false)) {
        // First load end after next_site() (a site fires several: frames, redirects).
        let site = NEXT_SITE.with(|n| *n.borrow());
        after(15000, move || {
            let b = browser.clone();
            cdp::eval(&browser, VIDEO_JS, move |state| {
                println!("[s7] site {site}: {}", state.as_str().unwrap_or("?"));
                let path = std::env::current_dir()
                    .unwrap()
                    .join(format!("target/shots/s7-site-{site}.png"));
                let next = b.clone();
                cdp::screenshot(&b, path, move || next_site(&next));
            });
        });
    }
}

fn next_site(browser: &Browser) {
    let index = NEXT_SITE.with(|n| *n.borrow());
    if index >= SITES.len() {
        println!("[s7] done");
        return;
    }
    NEXT_SITE.with(|n| *n.borrow_mut() = index + 1);
    ARMED.with(|a| a.replace(true));
    load(browser, SITES[index]);
}

fn load(browser: &Browser, url: &str) {
    if let Some(frame) = browser.main_frame() {
        frame.load_url(Some(&cs(url)));
    }
}

const COMPONENTS_JS: &str = r#"(() => {
  const text = n => n.nodeType === 3 ? n.textContent
    : [...(n.shadowRoot ? n.shadowRoot.childNodes : n.childNodes)].map(text).join(' ');
  const all = text(document.body).replace(/\s+/g, ' ');
  const count = (all.match(/Components \( ?\d+ ?\)/) || [''])[0];
  const widevine = (all.match(/Widevine[^]*?(Check for update|$)/) || ['Widevine not listed'])[0];
  return count + ' | ' + widevine.slice(0, 200);
})()"#;

/// Press "Check for update" on the Widevine entry of chrome://components.
const CHECK_WIDEVINE_JS: &str = r#"(() => {
  const all = [];
  const walk = n => { if (n.shadowRoot) walk(n.shadowRoot); n.childNodes.forEach(walk); if (n.tagName === 'BUTTON') all.push(n); };
  walk(document.body);
  const row = [...document.querySelectorAll('*')].find(e => e.children.length < 8 && /Widevine/.test(e.textContent) && e.querySelector && e.querySelector('button'));
  const button = row ? row.querySelector('button') : null;
  if (!button) return 'no Widevine button among ' + all.length + ' buttons';
  button.click();
  return 'clicked: ' + button.textContent.trim();
})()"#;

/// What each video on a site is doing, plus anything that reads like a refusal.
const VIDEO_JS: &str = r#"(() => {
  const videos = [...document.querySelectorAll('video')].map(v => ({
    readyState: v.readyState, paused: v.paused, time: +v.currentTime.toFixed(1),
    size: v.videoWidth + 'x' + v.videoHeight,
    frames: v.getVideoPlaybackQuality ? v.getVideoPlaybackQuality().totalVideoFrames : null,
    error: v.error ? v.error.code + ' ' + v.error.message : null,
    source: (v.currentSrc || '').slice(0, 24),
  }));
  const player = document.getElementById('movie_player');
  const stats = player && player.getStatsForNerds ? player.getStatsForNerds() : null;
  const body = document.body ? document.body.innerText : '';
  const refusal = (body.match(/[^.\n]*(not supported|unsupported|browser (is|isn't)|update your browser|codec)[^.\n]*/i) || [null])[0];
  return JSON.stringify({ host: location.host, title: document.title.slice(0, 60), videos,
    youtubeCodecs: stats && stats.codecs, refusal: refusal && refusal.slice(0, 160) });
})()"#;

fn serve(req: &Req) -> Resp {
    if req.path == "/s7.html" {
        return Resp::html(include_str!("pages/s7.html"));
    }
    if let Some(name) = req.path.strip_prefix("/media/") {
        // Only plain file names from the fixture folder.
        if name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
        {
            let path = std::env::current_dir()
                .unwrap()
                .join("fixtures/media")
                .join(name);
            if let Ok(bytes) = std::fs::read(path) {
                let mime = match name.rsplit('.').next().unwrap_or("") {
                    "mp4" => "video/mp4",
                    "webm" => "video/webm",
                    "ogv" | "ogg" => "application/ogg",
                    "m4a" => "audio/mp4",
                    "mp3" => "audio/mpeg",
                    "flac" => "audio/flac",
                    "wav" => "audio/wav",
                    _ => "application/octet-stream",
                };
                return Resp::new(mime, bytes);
            }
        }
    }
    let mut resp = Resp::new("text/plain", "not found");
    resp.status = 404;
    resp
}
