//! S2: network control. A local test server plays "the web"; the page `pages/s2.html` runs
//! each case and prints `SPIKE:s2 <case> <result>` lines. Covers: block by URL, local
//! stand-in, redirect, request header edits, cookie filtering, response header edits (four
//! ways), JSON body rewrite in a response filter, streaming filter, asynchronous verdict,
//! host resolution, and the per-request cost of the callbacks.
//!
//! `--baseline` runs with no request handler at all, to get the benchmark's zero point.
//! `--no-cdp` keeps the handler but leaves the DevTools Fetch domain off (use this one for
//! the benchmark). `--proxy-on-io` starts the replay handler's request from an IO-thread task
//! instead of a UI-thread one.

use crate::{
    Pane, Spike, arg, cdp, cs, open_window, post,
    server::{self, Req, Resp},
    us,
};
use cef::*;
use serde_json::{Value, json};
use std::{
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed},
        mpsc,
    },
    time::{Duration, Instant},
};

/// Fixture rule for the JSON rewrite. In the real app this comes from a pack, never from Rust.
const PRUNE_KEYS: &[&str] = &["adPlacements", "playerAds", "adSlots"];

static HITS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static HANDLER_NS: AtomicU64 = AtomicU64::new(0);
static HANDLER_CALLS: AtomicU64 = AtomicU64::new(0);
static BEFORE_NS: AtomicU64 = AtomicU64::new(0);
static BEFORE_CALLS: AtomicU64 = AtomicU64::new(0);

pub fn start() {
    let port = server::serve(0, serve);
    println!(
        "[s2] test server on 127.0.0.1:{port}, baseline={}",
        arg("baseline").is_some()
    );
    let url = format!("http://127.0.0.1:{port}/s2.html");
    open_window(
        "Renegade spike S2: network control",
        Spike::S2,
        vec![Pane::new("s2", &url)],
    );
}

pub fn report_at_exit() {
    let avg = |ns: &AtomicU64, calls: &AtomicU64| ns.load(Relaxed) / calls.load(Relaxed).max(1);
    println!(
        "[s2] time inside Rust per benchmark request: resource_request_handler {} ns avg over {} calls, on_before_resource_load {} ns avg over {} calls",
        avg(&HANDLER_NS, &HANDLER_CALLS),
        HANDLER_CALLS.load(Relaxed),
        avg(&BEFORE_NS, &BEFORE_CALLS),
        BEFORE_CALLS.load(Relaxed),
    );
}

// ---------------------------------------------------------------------------------------------
// The fake web.

fn serve(req: &Req) -> Resp {
    if req.path != "/tiny" {
        HITS.lock().unwrap().push(req.path.clone());
    }
    match req.path.as_str() {
        "/s2.html" => Resp::html(include_str!("pages/s2.html")),
        "/tiny" | "/async-allow" | "/async-block" | "/async-resolve" => {
            Resp::new("text/plain", "ok").header("Cache-Control", "no-store")
        }
        "/hits" => Resp::json(json!(*HITS.lock().unwrap()).to_string()),
        "/echo" => {
            let headers: serde_json::Map<String, Value> = req
                .headers
                .iter()
                .map(|(k, v)| (k.to_lowercase(), json!(v)))
                .collect();
            Resp::json(Value::Object(headers).to_string())
        }
        "/api/player.json" => Resp::json(player_json(4000)),
        "/api/player-gzip.json" => {
            Resp::json(gzip_stored(player_json(40).as_bytes())).header("Content-Encoding", "gzip")
        }
        "/api/slow.json" | "/slow-stream" => {
            let body = player_json(400);
            let chunk = body.len() / 8 + 1;
            let mut resp = Resp::json(body);
            resp.slow = Some((chunk, 150));
            resp
        }
        "/headers" => Resp::json("{}")
            .header("X-Server-Header", "original")
            .header("Set-Cookie", "tracker=abc; Max-Age=3600; Path=/")
            .header("Set-Cookie", "session=keep; Max-Age=3600; Path=/"),
        "/csp.html" => Resp::html(
            "<!doctype html><title>csp</title><p>csp test</p>\
             <script>parent.postMessage('inline script ran', '*')</script>",
        ),
        "/ads/tracker.js" => Resp::js("window.__tracker_ran = true;"),
        "/frame.html" | "/ads/frame.html" => {
            Resp::html("<script>parent.postMessage('frame loaded', '*')</script>")
        }
        _ => {
            let mut resp = Resp::new("text/plain", "not found");
            resp.status = 404;
            resp
        }
    }
}

/// A player-style API answer with ad fields mixed in. `filler` sets the size.
fn player_json(filler: usize) -> String {
    let formats: Vec<Value> = (0..filler)
        .map(|i| json!({ "itag": i, "url": format!("https://video.invalid/segment/{i}"), "quality": "hd1080" }))
        .collect();
    json!({
        "videoDetails": { "title": "Spike video", "lengthSeconds": 212 },
        "adPlacements": [{ "kind": "preroll" }, { "kind": "midroll" }],
        "playerAds": [{ "banner": true }],
        "streamingData": { "formats": formats, "adSlots": ["a", "b"] },
        "end": true
    })
    .to_string()
}

/// gzip with stored (uncompressed) deflate blocks: enough to test filters on encoded bodies.
fn gzip_stored(data: &[u8]) -> Vec<u8> {
    let mut crc = !0u32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
    let mut blocks = data.chunks(0xffff).peekable();
    while let Some(block) = blocks.next() {
        out.push(blocks.peek().is_none() as u8);
        out.extend((block.len() as u16).to_le_bytes());
        out.extend((!(block.len() as u16)).to_le_bytes());
        out.extend(block);
    }
    out.extend((!crc).to_le_bytes());
    out.extend((data.len() as u32).to_le_bytes());
    out
}

fn path_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let path = rest.find('/').map_or("/", |i| &rest[i..]);
    path.split(['?', '#']).next().unwrap_or(path)
}

// ---------------------------------------------------------------------------------------------
// Station 2 and 3: verdict and request headers. Everything below runs on the CEF IO thread.

pub fn request_handler() -> Option<RequestHandler> {
    arg("baseline").is_none().then(Requests::new)
}

wrap_request_handler! {
    struct Requests;

    impl RequestHandler {
        fn on_before_browse(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _user_gesture: i32,
            _is_redirect: i32,
        ) -> i32 {
            // Station 1: navigations (main frame and iframes) can be cancelled here, on the UI thread.
            let url = request.map(|request| us(&request.url())).unwrap_or_default();
            let cancel = url.contains("nav=blocked");
            if cancel {
                let main = frame.map(|frame| frame.is_main() != 0);
                println!("[s2] on_before_browse cancels {} main_frame={main:?} on_ui_thread={}", path_of(&url), currently_on(ThreadId::UI) != 0);
            }
            cancel as i32
        }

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
            let started = Instant::now();
            let url = us(&request?.url());
            // "none": Rust is entered once and declines to handle the request.
            let handler = (!url.contains("mode=none")).then(Resource::new);
            if url.contains("/tiny") {
                HANDLER_NS.fetch_add(started.elapsed().as_nanos() as u64, Relaxed);
                HANDLER_CALLS.fetch_add(1, Relaxed);
            }
            handler
        }
    }
}

wrap_resource_request_handler! {
    struct Resource;

    impl ResourceRequestHandler {
        fn on_before_resource_load(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            callback: Option<&mut Callback>,
        ) -> ReturnValue {
            let started = Instant::now();
            let (Some(request), Some(callback)) = (request, callback) else {
                return ReturnValue::CONTINUE;
            };
            let url = us(&request.url());
            let verdict = before_load(browser, request, callback, &url);
            if url.contains("/tiny") {
                BEFORE_NS.fetch_add(started.elapsed().as_nanos() as u64, Relaxed);
                BEFORE_CALLS.fetch_add(1, Relaxed);
            }
            verdict
        }

        fn resource_handler(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
        ) -> Option<ResourceHandler> {
            let request = request?;
            let url = us(&request.url());
            // Local stand-ins: the request never reaches the network.
            if url.starts_with("https://tracker.invalid/analytics.js") {
                return Some(stand_in("text/javascript", "window.__surrogate = 'analytics stub';"));
            }
            if url.starts_with("https://tracker.invalid/data.json") || path_of(&url) == "/standin.json" {
                return Some(stand_in("application/json", r#"{"standIn":true}"#));
            }
            if url.contains("mode=standin") {
                return Some(stand_in("text/plain", "ok"));
            }
            // Response header editing, way 3: fetch the real response ourselves and replay it.
            if url.contains("via=proxy") {
                return Some(Proxy::new(Arc::default()));
            }
            None
        }

        fn cookie_access_filter(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
        ) -> Option<CookieAccessFilter> {
            let url = us(&request?.url());
            (!url.contains("/tiny")).then(Cookies::new)
        }

        fn on_resource_response(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            response: Option<&mut Response>,
        ) -> i32 {
            // Response header editing, way 1: just try it. CEF documents the response as
            // read-only here; this prints what really happens.
            let (Some(request), Some(response)) = (request, response) else { return 0 };
            if us(&request.url()).contains("via=onresponse") {
                let read_only = response.is_read_only() != 0;
                response.set_header_by_name(
                    Some(&cs("Content-Security-Policy")),
                    Some(&cs("script-src 'none'")),
                    1,
                );
                response.set_header_by_name(Some(&cs("X-Renegade-Added")), Some(&cs("yes")), 1);
                let after = us(&response.header_by_name(Some(&cs("X-Renegade-Added"))));
                println!("[s2] on_resource_response: is_read_only={read_only}, X-Renegade-Added after set={after:?}");
            }
            0
        }

        fn resource_response_filter(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _response: Option<&mut Response>,
        ) -> Option<ResponseFilter> {
            let url = us(&request?.url());
            let path = path_of(&url);
            if path.starts_with("/api/") {
                return Some(Buffered::new(Arc::default(), prune_json));
            }
            // Response header editing, way 4 (CSP only): put the policy into the document.
            if url.contains("via=meta") {
                return Some(Buffered::new(Arc::default(), add_csp_meta));
            }
            if path == "/slow-stream" {
                return Some(Streaming::new(true, Arc::default()));
            }
            if url.contains("mode=filter") {
                return Some(Streaming::new(false, Arc::default()));
            }
            None
        }

        fn on_resource_load_complete(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            response: Option<&mut Response>,
            status: UrlrequestStatus,
            _received_content_length: i64,
        ) {
            let (Some(request), Some(response)) = (request, response) else { return };
            let url = us(&request.url());
            if path_of(&url).starts_with("/ads/") {
                let canceled = status == UrlrequestStatus::CANCELED;
                let failed = status == UrlrequestStatus::FAILED;
                println!(
                    "[s2] blocked {} ended: canceled={canceled} failed={failed} error={}",
                    path_of(&url),
                    response.error().get_raw(),
                );
            }
        }
    }
}

fn before_load(
    browser: Option<&mut Browser>,
    request: &mut Request,
    callback: &mut Callback,
    url: &str,
) -> ReturnValue {
    let path = path_of(url);

    // Block by URL.
    if path.starts_with("/ads/") {
        return ReturnValue::CANCEL;
    }

    // Redirect: changing the URL here is treated as a redirect.
    if path == "/redirect-me" {
        request.set_url(Some(&cs(&url.replace("/redirect-me", "/tiny"))));
    }

    // Edit request headers: add, overwrite, remove, and trim the referrer.
    if path == "/echo" || url.contains("mode=headers") {
        if path == "/echo" {
            let mut seen = CefStringMultimap::new();
            request.header_map(Some(&mut seen));
            let names: Vec<String> = seen.into_iter().map(|(name, _)| name).collect();
            println!("[s2] request headers visible in on_before_resource_load: {names:?}");
        }
        request.set_header_by_name(Some(&cs("Sec-GPC")), Some(&cs("1")), 1);
        request.set_header_by_name(Some(&cs("User-Agent")), Some(&cs("RenegadeSpike/1.0")), 1);
        request.set_header_by_name(Some(&cs("Accept-Language")), Some(&cs("tlh")), 1);
        // Removing means rebuilding the map without the header.
        let mut all = CefStringMultimap::new();
        request.header_map(Some(&mut all));
        let mut kept = CefStringMultimap::new();
        for (name, values) in all {
            if !name.eq_ignore_ascii_case("X-Remove-Me") {
                values.iter().for_each(|value| {
                    kept.append(&name, value);
                });
            }
        }
        request.set_header_map(Some(&mut kept));
        request.set_referrer(None, ReferrerPolicy::default());
    }

    // Asynchronous verdict: answer later, from a thread CEF knows nothing about.
    if path == "/async-allow" || path == "/async-block" {
        let (callback, allow) = (callback.clone(), path == "/async-allow");
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            if allow {
                callback.cont()
            } else {
                callback.cancel()
            }
        });
        return ReturnValue::CONTINUE_ASYNC;
    }
    // Same, with a hop to a long-lived worker thread and back (the shape of a Tokio call).
    if url.contains("mode=async") {
        let _ = verdict_thread().send(callback.clone());
        return ReturnValue::CONTINUE_ASYNC;
    }
    // Asynchronous verdict that first resolves a host name through the engine's resolver.
    if path == "/async-resolve" {
        let context = browser
            .and_then(|b| b.host())
            .and_then(|host| host.request_context());
        if let Some(context) = context {
            let mut resolved = Resolved::new(callback.clone(), Instant::now());
            context.resolve_host(Some(&cs("https://example.com")), Some(&mut resolved));
            return ReturnValue::CONTINUE_ASYNC;
        }
    }

    ReturnValue::CONTINUE
}

fn verdict_thread() -> &'static mpsc::Sender<Callback> {
    static SENDER: OnceLock<mpsc::Sender<Callback>> = OnceLock::new();
    SENDER.get_or_init(|| {
        let (sender, receiver) = mpsc::channel::<Callback>();
        std::thread::spawn(move || receiver.into_iter().for_each(|callback| callback.cont()));
        sender
    })
}

/// Read a string list that CEF lent to a callback. `CefStringList::clone()` on such a list
/// gives an empty one (it copies the opaque handle struct by value), so walk it directly.
fn list_items(list: &mut CefStringList) -> Vec<String> {
    let raw: *mut sys::_cef_string_list_t = list.into();
    // SAFETY: `raw` is the live list CEF passed to the callback.
    unsafe {
        (0..sys::cef_string_list_size(raw))
            .filter_map(|i| {
                let mut value = std::mem::zeroed();
                (sys::cef_string_list_value(raw, i, &mut value) > 0)
                    .then(|| CefString::from(std::ptr::from_ref(&value)).to_string())
            })
            .collect()
    }
}

wrap_resolve_callback! {
    struct Resolved {
        callback: Callback,
        started: Instant,
    }

    impl ResolveCallback {
        fn on_resolve_completed(&self, result: Errorcode, resolved_ips: Option<&mut CefStringList>) {
            let ips = resolved_ips.map(list_items).unwrap_or_default();
            println!(
                "[s2] resolve_host: error={} addresses={} first={:?} took={:?} on_ui_thread={}",
                result.get_raw(),
                ips.len(),
                ips.first(),
                self.started.elapsed(),
                currently_on(ThreadId::UI) != 0,
            );
            self.callback.cont();
        }
    }
}

wrap_cookie_access_filter! {
    struct Cookies;

    impl CookieAccessFilter {
        fn can_send_cookie(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            cookie: Option<&Cookie>,
        ) -> i32 {
            let name = cookie.map(|c| c.name.to_string()).unwrap_or_default();
            (name != "nosend") as i32
        }

        fn can_save_cookie(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            _response: Option<&mut Response>,
            cookie: Option<&Cookie>,
        ) -> i32 {
            let name = cookie.map(|c| c.name.to_string()).unwrap_or_default();
            (name != "tracker") as i32
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Local answers.

/// Copy the next piece of `data` into CEF's buffer. Returns 0 when everything was sent.
fn read_from(
    data: &[u8],
    pos: &mut usize,
    data_out: *mut u8,
    bytes_to_read: i32,
    bytes_read: Option<&mut i32>,
) -> i32 {
    let count = (data.len() - *pos).min(bytes_to_read.max(0) as usize);
    if count > 0 {
        // SAFETY: CEF guarantees `data_out` points at `bytes_to_read` writable bytes.
        unsafe { std::ptr::copy_nonoverlapping(data[*pos..].as_ptr(), data_out, count) };
        *pos += count;
    }
    if let Some(bytes_read) = bytes_read {
        *bytes_read = count as i32;
    }
    (count > 0) as i32
}

fn stand_in(mime: &str, body: &str) -> ResourceHandler {
    StandIn::new(
        mime.to_owned(),
        Arc::new(body.as_bytes().to_vec()),
        Arc::default(),
    )
}

wrap_resource_handler! {
    struct StandIn {
        mime: String,
        body: Arc<Vec<u8>>,
        pos: Arc<AtomicUsize>,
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
                response.set_mime_type(Some(&cs(&self.mime)));
                response.set_header_by_name(Some(&cs("Access-Control-Allow-Origin")), Some(&cs("*")), 1);
                response.set_header_by_name(Some(&cs("X-Renegade-Stand-In")), Some(&cs("1")), 1);
            }
            if let Some(response_length) = response_length {
                *response_length = self.body.len() as i64;
            }
        }

        fn read(&self, data_out: *mut u8, bytes_to_read: i32, bytes_read: Option<&mut i32>, _callback: Option<&mut ResourceReadCallback>) -> i32 {
            let mut pos = self.pos.load(Relaxed);
            let more = read_from(&self.body, &mut pos, data_out, bytes_to_read, bytes_read);
            self.pos.store(pos, Relaxed);
            more
        }
    }
}

/// A handler that loads the real resource itself (CefURLRequest), buffers it, and replays it
/// with edited response headers. Buffers the whole body: a streaming version is possible but
/// needs the pending-read callback dance.
#[derive(Default)]
struct ProxyState {
    body: Vec<u8>,
    pos: usize,
    upstream: Option<Response>,
    open: Option<Callback>,
    request: Option<Urlrequest>,
}

wrap_urlrequest_client! {
    struct ProxyClient {
        state: Arc<Mutex<ProxyState>>,
    }

    impl UrlrequestClient {
        fn on_download_data(&self, _request: Option<&mut Urlrequest>, data: *const u8, data_length: usize) {
            // SAFETY: CEF guarantees `data` points at `data_length` readable bytes.
            let bytes = unsafe { std::slice::from_raw_parts(data, data_length) };
            self.state.lock().unwrap().body.extend_from_slice(bytes);
        }

        fn on_request_complete(&self, request: Option<&mut Urlrequest>) {
            let open = {
                let mut state = self.state.lock().unwrap();
                state.upstream = request.and_then(|request| request.response());
                state.open.take()
            };
            // Outside the lock: cont() calls straight back into response_headers.
            if let Some(open) = open {
                open.cont();
            }
        }
    }
}

wrap_resource_handler! {
    struct Proxy {
        state: Arc<Mutex<ProxyState>>,
    }

    impl ResourceHandler {
        fn open(&self, request: Option<&mut Request>, handle_request: Option<&mut i32>, callback: Option<&mut Callback>) -> i32 {
            let (Some(request), Some(handle_request), Some(callback)) = (request, handle_request, callback) else {
                return 0;
            };
            let Some(inner) = request_create() else { return 0 };
            let mut headers = CefStringMultimap::new();
            request.header_map(Some(&mut headers));
            inner.set(Some(&CefString::from(&request.url())), Some(&CefString::from(&request.method())), None, Some(&mut headers));
            inner.set_flags(sys::cef_urlrequest_flags_t::UR_FLAG_ALLOW_STORED_CREDENTIALS.0);
            self.state.lock().unwrap().open = Some(callback.clone());
            // The upstream request is started from a posted task: calling urlrequest_create
            // directly inside open() aborts the process (see the S2 findings). No browser is
            // attached to it, so the Client's request handler does not see it again
            // (a RequestContextHandler would).
            let state = self.state.clone();
            let on_thread = if arg("proxy-on-io").is_some() { ThreadId::IO } else { ThreadId::UI };
            post(on_thread, 0, move || {
                let mut inner = inner;
                let mut client = ProxyClient::new(state.clone());
                let upstream = urlrequest_create(Some(&mut inner), Some(&mut client), None);
                    state.lock().unwrap().request = upstream;
            });
            *handle_request = 0;
            1
        }

        fn response_headers(&self, response: Option<&mut Response>, response_length: Option<&mut i64>, _redirect_url: Option<&mut CefString>) {
            let state = self.state.lock().unwrap();
            if let (Some(response), Some(upstream)) = (response, state.upstream.as_ref()) {
                response.set_status(upstream.status());
                response.set_mime_type(Some(&CefString::from(&upstream.mime_type())));
                let mut original = CefStringMultimap::new();
                upstream.header_map(Some(&mut original));
                let mut edited = CefStringMultimap::new();
                for (name, values) in original {
                    let drop = name.eq_ignore_ascii_case("X-Server-Header") || name.eq_ignore_ascii_case("Content-Length");
                    if !drop {
                        values.iter().for_each(|value| {
                            edited.append(&name, value);
                        });
                    }
                }
                edited.append("X-Renegade-Added", "yes");
                edited.append("Content-Security-Policy", "script-src 'none'");
                response.set_header_map(Some(&mut edited));
            }
            if let Some(response_length) = response_length {
                *response_length = state.body.len() as i64;
            }
        }

        fn read(&self, data_out: *mut u8, bytes_to_read: i32, bytes_read: Option<&mut i32>, _callback: Option<&mut ResourceReadCallback>) -> i32 {
            let mut state = self.state.lock().unwrap();
            let mut pos = state.pos;
            let more = read_from(&state.body, &mut pos, data_out, bytes_to_read, bytes_read);
            state.pos = pos;
            more
        }

        fn cancel(&self) {
            if let Some(request) = self.state.lock().unwrap().request.take() {
                request.cancel();
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Station 5: body filters.

fn prune_json(body: &[u8]) -> Vec<u8> {
    fn prune(value: &mut Value) {
        match value {
            Value::Object(map) => {
                map.retain(|key, _| !PRUNE_KEYS.contains(&key.as_str()));
                map.values_mut().for_each(prune);
            }
            Value::Array(items) => items.iter_mut().for_each(prune),
            _ => {}
        }
    }
    match serde_json::from_slice::<Value>(body) {
        Ok(mut value) => {
            prune(&mut value);
            value.to_string().into_bytes()
        }
        // Not JSON after all: pass the body through untouched.
        Err(_) => body.to_vec(),
    }
}

fn add_csp_meta(body: &[u8]) -> Vec<u8> {
    let mut out =
        br#"<meta http-equiv="Content-Security-Policy" content="script-src 'none'">"#.to_vec();
    out.extend_from_slice(body);
    out
}

#[derive(Default)]
struct BufferedState {
    input: Vec<u8>,
    output: Option<Vec<u8>>,
    pos: usize,
    calls: usize,
}

// Collects the whole body, transforms it once, then hands it out in pieces.
wrap_response_filter! {
    struct Buffered {
        state: Arc<Mutex<BufferedState>>,
        transform: fn(&[u8]) -> Vec<u8>,
    }

    impl ResponseFilter {
        fn init_filter(&self) -> i32 {
            1
        }

        fn filter(
            &self,
            data_in: Option<&mut Vec<u8>>,
            data_in_read: Option<&mut usize>,
            data_out: Option<&mut Vec<u8>>,
            data_out_written: Option<&mut usize>,
        ) -> ResponseFilterStatus {
            let (Some(read), Some(out), Some(written)) = (data_in_read, data_out, data_out_written) else {
                return ResponseFilterStatus::ERROR;
            };
            let mut state = self.state.lock().unwrap();
            state.calls += 1;
            let input = data_in.map(|data| data.as_slice()).unwrap_or_default();
            *read = input.len();
            *written = 0;
            if !input.is_empty() {
                state.input.extend_from_slice(input);
                return ResponseFilterStatus::NEED_MORE_DATA;
            }
            // Empty input: the response is complete. Transform once, then drain.
            if state.output.is_none() {
                let output = (self.transform)(&state.input);
                println!(
                    "[s2] buffered filter: {} bytes in over {} calls, {} bytes out",
                    state.input.len(),
                    state.calls - 1,
                    output.len(),
                );
                state.output = Some(output);
            }
            let pos = state.pos;
            let output = state.output.as_deref().unwrap_or_default();
            let count = (output.len() - pos).min(out.len());
            out[..count].copy_from_slice(&output[pos..pos + count]);
            let finished = pos + count == output.len();
            *written = count;
            state.pos += count;
            if finished { ResponseFilterStatus::DONE } else { ResponseFilterStatus::NEED_MORE_DATA }
        }
    }
}

// Rewrites each piece as it arrives (here: upper-cases it, or copies it unchanged).
wrap_response_filter! {
    struct Streaming {
        upper: bool,
        calls: Arc<AtomicUsize>,
    }

    impl ResponseFilter {
        fn init_filter(&self) -> i32 {
            1
        }

        fn filter(
            &self,
            data_in: Option<&mut Vec<u8>>,
            data_in_read: Option<&mut usize>,
            data_out: Option<&mut Vec<u8>>,
            data_out_written: Option<&mut usize>,
        ) -> ResponseFilterStatus {
            let (Some(read), Some(out), Some(written)) = (data_in_read, data_out, data_out_written) else {
                return ResponseFilterStatus::ERROR;
            };
            let input = data_in.map(|data| data.as_slice()).unwrap_or_default();
            let count = input.len().min(out.len());
            out[..count].copy_from_slice(&input[..count]);
            if self.upper {
                out[..count].make_ascii_uppercase();
                let call = self.calls.fetch_add(1, Relaxed);
                println!("[s2] streaming filter call {call}: {count} bytes (out buffer {})", out.len());
            }
            *read = count;
            *written = count;
            ResponseFilterStatus::DONE
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Response header editing, way 2: the DevTools Fetch domain, paused at the response stage.

pub fn on_created(browser: &Browser) {
    // `--no-cdp` leaves the Fetch domain off: enabling it puts DevTools into the path of
    // every request, which would otherwise be counted as callback overhead in the benchmark.
    if arg("baseline").is_some() || arg("no-cdp").is_some() {
        return;
    }
    cdp::attach(browser);
    cdp::on_event(|browser, msg| {
        if msg["method"] != "Fetch.requestPaused" {
            return;
        }
        let params = &msg["params"];
        let mut headers: Vec<Value> = params["responseHeaders"]
            .as_array()
            .map(|headers| {
                headers
                    .iter()
                    .filter(|h| h["name"] != "X-Server-Header")
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        headers.push(json!({ "name": "X-Renegade-Added", "value": "yes" }));
        headers.push(json!({ "name": "Content-Security-Policy", "value": "script-src 'none'" }));
        let params = json!({
            "requestId": params["requestId"],
            "responseCode": params["responseStatusCode"],
            "responseHeaders": headers,
        });
        cdp::send(browser, None, "Fetch.continueResponse", params, |reply| {
            println!(
                "[s2] Fetch.continueResponse reply: {}",
                reply.get("error").unwrap_or(&reply["result"])
            );
        });
    });
    let patterns =
        json!({ "patterns": [{ "urlPattern": "*via=fetch*", "requestStage": "Response" }] });
    cdp::send_all(browser, vec![("Fetch.enable", patterns)], || {});
}
