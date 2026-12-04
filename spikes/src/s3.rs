//! S3: personas. Four browser views side by side on the same site, each in its own
//! `RequestContext`: "alpha" and "beta" with their own storage directory, "burner1" and
//! "burner2" in memory. The test site signs each pane in under its own name on first visit.
//! Run it twice: alpha and beta must still be signed in, the burners must start fresh.
//! After shutdown the profile directory is scanned for the markers each pane stored.
//!
//! `--nested` puts the persona directories two levels down (`personas/<name>`) instead of
//! directly under `root_cache_path`. `--windows` opens one Chrome style window per persona
//! instead of four Alloy style views in one window.

use crate::{
    Pane, Spike, after, arg, cs, open_window, profile_dir,
    server::{self, Req, Resp},
    us,
};
use cef::*;
use std::{
    cell::RefCell,
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

/// Fixed, so that the site's origin (and with it localStorage and IndexedDB) survives a restart.
const PORT: u16 = 47811;
const MARK: &str = "RENEGADEMARK-";

const PANES: [&str; 4] = ["alpha", "beta", "burner1", "burner2"];

thread_local! {
    static READY: RefCell<Vec<(String, RequestContext)>> = const { RefCell::new(Vec::new()) };
}

wrap_request_context_handler! {
    struct ContextReady {
        tag: String,
        root: PathBuf,
        asked: Instant,
    }

    impl RequestContextHandler {
        // A browser view can only be created on an initialized context: browser_view_create
        // returns None before this callback. So collect the contexts here, then open the window.
        fn on_request_context_initialized(&self, context: Option<&mut RequestContext>) {
            let Some(context) = context else { return };
            let path = us(&context.cache_path());
            let shown = Path::new(&path).strip_prefix(&self.root).map(|p| format!("<root>/{}", p.display())).unwrap_or(path);
            println!("[s3] context {} initialized after {:?}: cache_path={shown:?}", self.tag, self.asked.elapsed());
            let all = READY.with(|ready| {
                let mut ready = ready.borrow_mut();
                ready.push((self.tag.clone(), context.clone()));
                (ready.len() == PANES.len()).then(|| std::mem::take(&mut *ready))
            });
            let Some(mut all) = all else { return };
            all.sort_by_key(|(tag, _)| PANES.iter().position(|pane| pane == tag));
            let panes: Vec<Pane> = all
                .into_iter()
                .map(|(tag, context)| {
                    let mut pane = Pane::new(&tag, &format!("http://127.0.0.1:{PORT}/s3?as={tag}"));
                    pane.context = Some(context);
                    pane
                })
                .collect();
            if arg("windows").is_some() {
                // One Chrome style window per persona.
                for pane in panes {
                    open_window(&format!("Renegade spike S3: {}", pane.tag), Spike::S3, vec![pane]);
                }
            } else {
                // All four side by side in one window (Alloy style views).
                open_window("Renegade spike S3: personas (alpha | beta | burner1 | burner2)", Spike::S3, panes);
            }
        }
    }
}

pub fn start() {
    server::serve(PORT, serve);
    let root = profile_dir("s3");
    for tag in PANES {
        // Burners get an empty cache_path: an in-memory ("incognito") context.
        let dir = match (tag.starts_with("burner"), arg("nested").is_some()) {
            (true, _) => None,
            (false, true) => Some(root.join("personas").join(tag)),
            (false, false) => Some(root.join(tag)),
        };
        let settings = RequestContextSettings {
            cache_path: dir
                .map(|dir| cs(&dir.to_string_lossy()))
                .unwrap_or_default(),
            ..Default::default()
        };
        let mut handler = ContextReady::new(tag.to_owned(), root.clone(), Instant::now());
        let context = request_context_create_context(Some(&settings), Some(&mut handler));
        println!("[s3] context {tag}: created={}", context.is_some());
    }
}

fn nonce() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format!("{:08x}", now.subsec_nanos())
}

/// The fake site: signs the visitor in as `?as=` unless a session cookie came with the request.
fn serve(req: &Req) -> Resp {
    if req.path != "/s3" {
        let mut resp = Resp::new("text/plain", "not found");
        resp.status = 404;
        return resp;
    }
    let who = req.q("as").unwrap_or("nobody");
    let session = req.header("Cookie").and_then(|cookies| {
        cookies
            .split("; ")
            .find_map(|cookie| cookie.strip_prefix("session="))
    });
    let page = include_str!("pages/s3.html")
        .replace("{{as}}", who)
        .replace("{{session}}", session.unwrap_or(""))
        .replace("{{nonce}}", &nonce());
    let mut resp = Resp::html(page).header("Cache-Control", "no-store");
    if session.is_none() {
        // A persistent login cookie and a session-only one (no expiry).
        let login = format!("session={who}-{}; Max-Age=86400; Path=/; HttpOnly", nonce());
        resp = resp
            .header("Set-Cookie", &login)
            .header("Set-Cookie", &format!("tab={who}; Path=/"));
    }
    resp
}

wrap_cookie_visitor! {
    struct PrintCookies {
        tag: String,
    }

    impl CookieVisitor {
        fn visit(&self, cookie: Option<&Cookie>, count: i32, total: i32, _delete_cookie: Option<&mut i32>) -> i32 {
            if let Some(cookie) = cookie {
                println!(
                    "[s3] {} jar {}/{total}: {}={} httponly={} expires={}",
                    self.tag,
                    count + 1,
                    cookie.name,
                    cookie.value,
                    cookie.httponly,
                    cookie.has_expires,
                );
            }
            1
        }
    }
}

/// Ask the pane's own cookie manager what it holds (this also sees HttpOnly cookies).
pub fn on_load_end(browser: &Browser, tag: &str) {
    let (browser, tag) = (browser.clone(), tag.to_owned());
    after(1000, move || {
        let manager = browser
            .host()
            .and_then(|host| host.request_context())
            .and_then(|context| context.cookie_manager(None));
        if let Some(manager) = manager {
            manager.visit_all_cookies(Some(&mut PrintCookies::new(tag)));
        }
    });
}

/// After CEF has shut down: which directories exist, and whose markers are on disk?
pub fn report_after_shutdown() {
    let root = profile_dir("s3");
    let mut found = BTreeSet::new();
    let mut files = 0usize;
    scan(&root, &root, &mut found, &mut files);
    let entries: Vec<String> = std::fs::read_dir(&root)
        .map(|dir| {
            dir.flatten()
                .filter(|e| e.path().is_dir())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    println!("[s3] directories under root_cache_path: {entries:?}");
    println!("[s3] scanned {files} files; markers found on disk:");
    for hit in &found {
        println!("[s3]   {hit}");
    }
    for burner in ["burner1", "burner2"] {
        let on_disk = found
            .iter()
            .any(|hit| hit.contains(&format!("{MARK}{burner}")));
        println!("[s3] {burner} marker on disk: {on_disk}");
    }
}

/// Look for `RENEGADEMARK-<name>` in every file, as plain bytes and as UTF-16LE.
fn scan(root: &Path, dir: &Path, found: &mut BTreeSet<String>, files: &mut usize) {
    let wide: Vec<u8> = MARK.bytes().flat_map(|b| [b, 0]).collect();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan(root, &path, found, files);
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        *files += 1;
        for (pattern, step) in [(MARK.as_bytes(), 1), (wide.as_slice(), 2)] {
            for start in (0..bytes.len().saturating_sub(pattern.len()))
                .filter(|&i| bytes[i..].starts_with(pattern))
            {
                let name: String = bytes[start + pattern.len()..]
                    .iter()
                    .step_by(step)
                    .map(|&b| b as char)
                    .take_while(|c| c.is_ascii_alphanumeric())
                    .collect();
                let file = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .display()
                    .to_string();
                let top = file
                    .split(['\\', '/'])
                    .take(2)
                    .collect::<Vec<_>>()
                    .join("/");
                found.insert(format!("{MARK}{name} in {top}/..."));
            }
        }
    }
}
