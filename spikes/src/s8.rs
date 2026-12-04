//! S8: site data. Persona alpha stores everything a site can store on two origins
//! (`127.0.0.1` = site A, `localhost` = site B); persona beta stores on site A too. Then, step
//! by step: storage sizes, clearing one origin's storage through DevTools, five ways to drop
//! one site's HTTP cache (the server counts which requests reach it), and clearing cookies.
//! `--no-history` sets Chromium's own history off for the persona (`history.saving_disabled`).

use crate::{
    Pane, Spike, after, arg, cdp, cs, open_window, profile_dir,
    server::{self, Req, Resp},
    us,
};
use cef::*;
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{Arc, Mutex, atomic::AtomicUsize},
};

const PORT: u16 = 47818;
static HITS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn site(name: &str) -> String {
    let host = if name == "A" {
        "127.0.0.1"
    } else {
        "localhost"
    };
    format!("http://{host}:{PORT}")
}

thread_local! {
    static BROWSERS: RefCell<HashMap<String, Browser>> = RefCell::default();
    static READY: RefCell<Vec<(String, RequestContext)>> = const { RefCell::new(Vec::new()) };
    static STEPS: RefCell<Vec<Step>> = const { RefCell::new(Vec::new()) };
    /// Called at the next main-frame load end of persona alpha.
    static ON_LOAD: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}

// ---------------------------------------------------------------------------------------------
// The steps. Each runs, prints, and then calls the next.

enum Step {
    Nav(&'static str),
    Eval(&'static str, &'static str),
    EvalBeta(&'static str),
    Cdp(&'static str, &'static str, fn() -> Value),
    Hits(&'static str),
    ClearHttpCache,
}

fn steps() -> Vec<Step> {
    use Step::*;
    vec![
        Nav("A"),
        Eval("store A", "store('A-alpha')"),
        Nav("B"),
        Eval("store B", "store('B-alpha')"),
        Cdp(
            "size of A",
            "Storage.getUsageAndQuota",
            || json!({ "origin": site("A") }),
        ),
        Cdp(
            "size of B",
            "Storage.getUsageAndQuota",
            || json!({ "origin": site("B") }),
        ),
        Hits("after storing (one request each for cached.js)"),
        Nav("A"),
        Eval("cached.js again on A", "fetchCached()"),
        Hits("after fetching cached.js again (should not have reached the server)"),
        // Dev refresh: storage and service workers, not cookies.
        Cdp(
            "clear A's storage",
            "Storage.clearDataForOrigin",
            || json!({ "origin": site("A"), "storageTypes": "local_storage,indexeddb,cache_storage,service_workers" }),
        ),
        Eval("A after clearing A", "check()"),
        Cdp(
            "size of A after clearing",
            "Storage.getUsageAndQuota",
            || json!({ "origin": site("A") }),
        ),
        Nav("B"),
        Eval("B after clearing A", "check()"),
        EvalBeta("persona beta's A after clearing alpha's A"),
        // HTTP cache, one site: 1. the real server answers with Clear-Site-Data.
        Nav("A"),
        Eval(
            "way 1: server sends Clear-Site-Data",
            "hit('/clear-site-data')",
        ),
        Eval("cached.js on A", "fetchCached()"),
        Nav("B"),
        Eval("cached.js on B", "fetchCached()"),
        Hits("after way 1"),
        // 2. A local stand-in answers with Clear-Site-Data (CEF ResourceHandler).
        Nav("A"),
        Eval(
            "way 2: stand-in sends Clear-Site-Data",
            "hit('/__renegade_clear')",
        ),
        Eval("cached.js on A", "fetchCached()"),
        Hits("after way 2"),
        // 3. DevTools Fetch.fulfillRequest answers with Clear-Site-Data.
        Cdp(
            "enable Fetch",
            "Fetch.enable",
            || json!({ "patterns": [{ "urlPattern": "*__fetch_clear*" }] }),
        ),
        Eval(
            "way 3: Fetch.fulfillRequest sends Clear-Site-Data",
            "hit('/__fetch_clear')",
        ),
        Cdp("disable Fetch", "Fetch.disable", || json!({})),
        Eval("cached.js on A", "fetchCached()"),
        Hits("after way 3"),
        // 4. The whole persona's cache (CEF RequestContext::clear_http_cache).
        ClearHttpCache,
        Eval("cached.js on A", "fetchCached()"),
        Nav("B"),
        Eval("cached.js on B", "fetchCached()"),
        Hits("after way 4"),
        // 5. DevTools Network.clearBrowserCache.
        Cdp(
            "way 5: Network.clearBrowserCache",
            "Network.clearBrowserCache",
            || json!({}),
        ),
        Eval("cached.js on B", "fetchCached()"),
        Hits("after way 5"),
        // Sign out: cookies only.
        Nav("A"),
        Eval("store A again", "store('A-again')"),
        Cdp(
            "clear A's cookies",
            "Storage.clearDataForOrigin",
            || json!({ "origin": site("A"), "storageTypes": "cookies" }),
        ),
        Eval("A after clearing its cookies", "check()"),
        Nav("B"),
        Eval("B after clearing A's cookies", "check()"),
    ]
}

fn run() {
    let Some(step) = STEPS.with(|s| {
        let mut list = s.borrow_mut();
        (!list.is_empty()).then(|| list.remove(0))
    }) else {
        println!("[s8] done");
        return;
    };
    let next = || after(200, run);
    let Some(alpha) = browser("alpha") else {
        return;
    };
    match step {
        Step::Nav(name) => {
            ON_LOAD.with(|o| *o.borrow_mut() = Some(Box::new(next)));
            if let Some(frame) = alpha.main_frame() {
                frame.load_url(Some(&cs(&format!("{}/s8.html", site(name)))));
            }
        }
        Step::Eval(label, js) => cdp::eval(&alpha, js, move |v| {
            println!("[s8] {label}: {v}");
            next();
        }),
        Step::EvalBeta(label) => {
            let Some(beta) = browser("beta") else {
                return next();
            };
            cdp::eval(&beta, "check()", move |v| {
                println!("[s8] {label}: {v}");
                next();
            })
        }
        Step::Cdp(label, method, params) => {
            cdp::send(&alpha, None, method, params(), move |reply| {
                let result = reply
                    .get("error")
                    .cloned()
                    .unwrap_or_else(|| summarize(&reply["result"]));
                println!("[s8] {label}: {result}");
                next();
            })
        }
        Step::Hits(label) => {
            let mut counts: HashMap<String, usize> = HashMap::new();
            for hit in HITS.lock().unwrap().iter() {
                *counts.entry(hit.clone()).or_default() += 1;
            }
            let mut counts: Vec<_> = counts.into_iter().collect();
            counts.sort();
            println!("[s8] requests for cached.js that reached the server, {label}: {counts:?}");
            next();
        }
        Step::ClearHttpCache => {
            let context = alpha.host().and_then(|h| h.request_context());
            match context {
                Some(context) => {
                    let mut done = Done::new(Arc::new(Mutex::new(Some(Box::new(move || {
                        println!("[s8] way 4: RequestContext::clear_http_cache completed");
                        next();
                    })
                        as Box<dyn FnOnce() + Send>))));
                    context.clear_http_cache(Some(&mut done));
                }
                None => next(),
            }
        }
    }
}

/// Storage.getUsageAndQuota answers with a long breakdown; keep the non-zero parts.
fn summarize(result: &Value) -> Value {
    let Some(usage) = result.get("usage") else {
        return result.clone();
    };
    let parts: Vec<Value> = result["usageBreakdown"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|p| p["usage"].as_f64().unwrap_or(0.0) > 0.0)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    json!({ "usage": usage, "nonZero": parts })
}

wrap_completion_callback! {
    struct Done {
        f: Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>,
    }

    impl CompletionCallback {
        fn on_complete(&self) {
            // Hop to the UI thread, where the steps live.
            if let Some(f) = self.f.lock().unwrap().take() {
                after(0, f);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Start-up.

wrap_request_context_handler! {
    struct ContextReady {
        tag: String,
    }

    impl RequestContextHandler {
        fn on_request_context_initialized(&self, context: Option<&mut RequestContext>) {
            let Some(context) = context else { return };
            if arg("no-history").is_some() {
                let mut value = value_create();
                if let Some(value) = value.as_mut() {
                    value.set_bool(1);
                }
                let name = cs("history.saving_disabled");
                let has = context.has_preference(Some(&name));
                let can = context.can_set_preference(Some(&name));
                let mut error = CefString::default();
                let ok = context.set_preference(Some(&name), value.as_mut(), Some(&mut error));
                let now = context.preference(Some(&name)).map(|v| v.bool()).unwrap_or(-1);
                let kind = value.as_ref().map(|v| v.get_type().get_raw()).unwrap_or(-1);
                let current = context.preference(Some(&name)).map(|v| v.get_type().get_raw()).unwrap_or(-1);
                let wanted = value.as_ref().map(|v| v.bool()).unwrap_or(-1);
                println!("[s8] value type {kind} (bool {wanted}), stored preference type {current}");
                println!("[s8] {}: history.saving_disabled has={has} can_set={can} set={ok} now={now} {error}", self.tag);
            }
            let all = READY.with(|r| {
                let mut r = r.borrow_mut();
                r.push((self.tag.clone(), context.clone()));
                (r.len() == 2).then(|| std::mem::take(&mut *r))
            });
            for (tag, context) in all.into_iter().flatten() {
                let mut pane = Pane::new(&tag, &format!("{}/s8.html", site("A")));
                pane.context = Some(context);
                open_window(&format!("S8 {tag}"), Spike::S8, vec![pane]);
            }
        }
    }
}

pub fn start() {
    server::serve(PORT, serve);
    let root = profile_dir("s8");
    for tag in ["alpha", "beta"] {
        let settings = RequestContextSettings {
            cache_path: cs(&root.join(tag).to_string_lossy()),
            ..Default::default()
        };
        request_context_create_context(
            Some(&settings),
            Some(&mut ContextReady::new(tag.to_owned())),
        );
    }
}

fn browser(tag: &str) -> Option<Browser> {
    BROWSERS.with(|b| b.borrow().get(tag).cloned())
}

pub fn on_created(browser: &Browser, tag: &str) {
    BROWSERS.with(|b| b.borrow_mut().insert(tag.to_owned(), browser.clone()));
    cdp::attach(browser);
    if tag == "alpha" {
        // Way 3 of clearing one site's HTTP cache: answer from DevTools with the header.
        cdp::on_event(|browser, msg| {
            if msg["method"] != "Fetch.requestPaused" {
                return;
            }
            let params = json!({
                "requestId": msg["params"]["requestId"],
                "responseCode": 200,
                "responseHeaders": [{ "name": "Clear-Site-Data", "value": "\"cache\"" }, { "name": "Content-Type", "value": "text/plain" }],
                "body": "b2s=",
            });
            cdp::send(browser, None, "Fetch.fulfillRequest", params, |r| {
                if let Some(e) = r.get("error") {
                    println!("[s8] Fetch.fulfillRequest: {e}");
                }
            });
        });
    }
}

pub fn on_load_end(browser: &Browser, tag: &str, url: &str) {
    if !url.contains("/s8.html") {
        return;
    }
    if let Some(next) = ON_LOAD.with(|o| o.borrow_mut().take()) {
        return next();
    }
    let browser = browser.clone();
    match tag {
        // First load of each persona: beta stores on A; alpha starts the steps.
        "beta" => cdp::eval(&browser, "store('A-beta')", |v| {
            println!("[s8] persona beta: {v}")
        }),
        "alpha" => {
            STEPS.with(|s| *s.borrow_mut() = steps());
            after(1500, run);
        }
        _ => {}
    }
}

/// After shutdown: did Chromium write its own history for the persona?
pub fn report_after_shutdown() {
    let history = profile_dir("s8").join("alpha").join("History");
    let size = std::fs::metadata(&history).map(|m| m.len()).unwrap_or(0);
    let bytes = std::fs::read(&history).unwrap_or_default();
    let mentions = bytes
        .windows(b"/s8.html".len())
        .filter(|w| *w == b"/s8.html")
        .count();
    println!(
        "[s8] Chromium's own History file for alpha: {size} bytes, mentions of /s8.html: {mentions}"
    );
}

// ---------------------------------------------------------------------------------------------
// The two sites (same server, two host names).

fn serve(req: &Req) -> Resp {
    let host = req
        .header("Host")
        .unwrap_or_default()
        .split(':')
        .next()
        .unwrap_or_default()
        .to_owned();
    let site = if host == "localhost" { "B" } else { "A" };
    match req.path.as_str() {
        "/s8.html" => Resp::html(include_str!("pages/s8.html")).header("Cache-Control", "no-store"),
        "/sw.js" => Resp::js("self.addEventListener('fetch', () => {});"),
        "/cached.js" => {
            HITS.lock().unwrap().push(site.to_owned());
            Resp::js("// cacheable").header("Cache-Control", "max-age=3600")
        }
        "/set-cookie" => Resp::new("text/plain", "ok")
            .header(
                "Set-Cookie",
                &format!("hidden={site}; Max-Age=3600; Path=/; HttpOnly"),
            )
            .header("Cache-Control", "no-store"),
        "/echo-cookie" => Resp::new("text/plain", req.header("Cookie").unwrap_or("").to_owned())
            .header("Cache-Control", "no-store"),
        "/clear-site-data" => Resp::new("text/plain", "ok")
            .header("Clear-Site-Data", "\"cache\"")
            .header("Cache-Control", "no-store"),
        _ => {
            let mut resp = Resp::new("text/plain", "not found");
            resp.status = 404;
            resp
        }
    }
}

// Way 2: a local stand-in answers with the header, the request never reaches the network.
pub fn request_handler() -> Option<RequestHandler> {
    Some(Requests::new())
}

wrap_request_handler! {
    struct Requests;

    impl RequestHandler {
        fn resource_request_handler(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _is_navigation: i32,
            _is_download: i32,
            _request_initiator: Option<&CefString>,
            _disable_default_handling: Option<&mut i32>,
        ) -> Option<ResourceRequestHandler> {
            us(&request?.url()).contains("/__renegade_clear").then(StandInRequest::new)
        }
    }
}

wrap_resource_request_handler! {
    struct StandInRequest;

    impl ResourceRequestHandler {
        fn resource_handler(&self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>, _request: Option<&mut Request>) -> Option<ResourceHandler> {
            Some(ClearStandIn::new(Arc::default()))
        }
    }
}

wrap_resource_handler! {
    struct ClearStandIn {
        done: Arc<AtomicUsize>,
    }

    impl ResourceHandler {
        fn open(&self, _request: Option<&mut Request>, handle_request: Option<&mut i32>, _callback: Option<&mut Callback>) -> i32 {
            if let Some(handle_request) = handle_request {
                *handle_request = 1;
            }
            1
        }

        fn response_headers(&self, response: Option<&mut Response>, response_length: Option<&mut i64>, _redirect_url: Option<&mut CefString>) {
            if let Some(response) = response {
                response.set_status(200);
                response.set_mime_type(Some(&cs("text/plain")));
                response.set_header_by_name(Some(&cs("Clear-Site-Data")), Some(&cs("\"cache\"")), 1);
            }
            if let Some(response_length) = response_length {
                *response_length = 2;
            }
        }

        fn read(&self, data_out: *mut u8, bytes_to_read: i32, bytes_read: Option<&mut i32>, _callback: Option<&mut ResourceReadCallback>) -> i32 {
            use std::sync::atomic::Ordering::Relaxed;
            if self.done.swap(1, Relaxed) == 1 || bytes_to_read < 2 {
                return 0;
            }
            // SAFETY: CEF guarantees `data_out` points at `bytes_to_read` writable bytes.
            unsafe { std::ptr::copy_nonoverlapping(b"ok".as_ptr(), data_out, 2) };
            if let Some(bytes_read) = bytes_read {
                *bytes_read = 2;
            }
            1
        }
    }
}
