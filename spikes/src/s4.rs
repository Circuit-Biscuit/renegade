//! S4: injection and overrides. One browser view on a local probe page (`pages/s4.html`)
//! that reports, for the main frame, a same-origin iframe, a cross-site iframe, an
//! about:blank iframe and four kinds of worker: which injected marker was already there when
//! the context's own first script ran, and what the identity APIs answer.
//!
//! Injection is done four ways at once, each with its own marker:
//!   `__renegade_renderer`  renderer process, `RenderProcessHandler::on_context_created`
//!   `__renegade_cdp`       DevTools `Page.addScriptToEvaluateOnNewDocument`
//!   `__renegade_worker`    DevTools auto-attach to worker targets, paused at start
//!   `__renegade_filter`    a response filter that prepends to worker scripts
//!
//! `--forward` also applies the Emulation overrides to every auto-attached child target
//! (cross-site iframes, workers). `--creep` visits a public fingerprinting test page after
//! the local probe and saves a screenshot and its text to `target/shots/`.

use crate::{
    Pane, Spike, after, arg, cdp, cs, open_window,
    server::{self, Req, Resp},
    us,
};
use cef::*;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU16, Ordering::Relaxed},
    },
};

const EXTRA_KEY: &str = "renegade_inject";
const RENDERER_JS: &str = "self.__renegade_renderer = { readyState: document.readyState, hasDocumentElement: !!document.documentElement, href: location.href };";
const CDP_JS: &str = "self.__renegade_cdp = { readyState: document.readyState, hasDocumentElement: !!document.documentElement };";
const WORKER_JS: &str = "self.__renegade_worker = 'evaluated while paused at start';";
const FILTER_JS: &str = "self.__renegade_filter = 'prepended by response filter';\n";
const CREEP_URL: &str = "https://abrahamjuliot.github.io/creepjs/";

static PORT: AtomicU16 = AtomicU16::new(0);
static SEEN: Mutex<Vec<Value>> = Mutex::new(Vec::new());

/// Deliberately odd values, so that every answer shows at a glance whether it was overridden.
fn overrides() -> Vec<(&'static str, Value)> {
    let brands = json!([{ "brand": "Renegade Probe", "version": "199" }, { "brand": "Chromium", "version": "199" }]);
    vec![
        (
            "Emulation.setUserAgentOverride",
            json!({
                "userAgent": "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/199.0.0.0 Safari/537.36",
                "acceptLanguage": "sv-SE,sv;q=0.9",
                "platform": "Linux x86_64",
                "userAgentMetadata": {
                    "brands": brands, "fullVersionList": brands, "platform": "Linux", "platformVersion": "6.5.0",
                    "architecture": "arm", "model": "", "mobile": false, "bitness": "64", "wow64": false,
                },
            }),
        ),
        ("Emulation.setLocaleOverride", json!({ "locale": "sv-SE" })),
        (
            "Emulation.setTimezoneOverride",
            json!({ "timezoneId": "Pacific/Auckland" }),
        ),
        (
            "Emulation.setGeolocationOverride",
            json!({ "latitude": -39.2968, "longitude": 174.0634, "accuracy": 25 }),
        ),
        (
            "Emulation.setHardwareConcurrencyOverride",
            json!({ "hardwareConcurrency": 6 }),
        ),
        (
            "Emulation.setDeviceMetricsOverride",
            json!({
                "width": 0, "height": 0, "deviceScaleFactor": 0, "mobile": false, "screenWidth": 1234, "screenHeight": 777,
            }),
        ),
    ]
}

pub fn start() {
    let port = server::serve(0, serve);
    PORT.store(port, Relaxed);
    println!("[s4] test server on 127.0.0.1:{port} (cross-site frame uses localhost:{port})");

    // The script for the renderer hook travels in extra_info, which CEF hands to
    // RenderProcessHandler::on_browser_created in the renderer process.
    let extra_info = dictionary_value_create();
    if let Some(extra_info) = &extra_info {
        extra_info.set_string(Some(&cs(EXTRA_KEY)), Some(&cs(RENDERER_JS)));
    }
    // A context of our own, to see which requests reach a context-level handler.
    let context = request_context_create_context(
        Some(&RequestContextSettings::default()),
        Some(&mut ContextRequests::new()),
    );
    // Start on about:blank: the overrides must be in place before the first real navigation.
    let mut pane = Pane::new("s4", "about:blank");
    pane.extra_info = extra_info;
    pane.context = context;
    // The in-memory context is ready at once, but only after this task returns.
    after(300, move || {
        open_window(
            "Renegade spike S4: injection and overrides",
            Spike::S4,
            vec![pane],
        )
    });
}

// ---------------------------------------------------------------------------------------------
// Browser process: DevTools protocol set-up, then navigate.

pub fn on_created(browser: &Browser, _tag: &str) {
    cdp::attach(browser);
    cdp::on_event(on_cdp_event);

    // The DictionaryValue flavour of the API, used once to show it works.
    let id = cdp::execute_method(
        browser,
        "Emulation.setHardwareConcurrencyOverride",
        &json!({ "hardwareConcurrency": 6 }),
    );
    println!("[s4] execute_dev_tools_method returned message id {id}");

    let attach = match arg("no-attach") {
        // M3: without it, for the time workers and frames take to start when nothing waits.
        Some(_) => json!({ "autoAttach": false, "waitForDebuggerOnStart": false, "flatten": true }),
        None => json!({ "autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true }),
    };
    let mut calls = vec![
        ("Page.enable", json!({})),
        // Auto-attach to iframes in other processes and to workers, paused before they run.
        ("Target.setAutoAttach", attach),
        (
            "Page.addScriptToEvaluateOnNewDocument",
            json!({ "source": CDP_JS, "runImmediately": true }),
        ),
    ];
    calls.extend(overrides());
    let target = browser.clone();
    cdp::send_all(browser, calls, move || {
        let url = format!("http://127.0.0.1:{}/s4.html", PORT.load(Relaxed));
        println!("[s4] overrides applied, navigating");
        if let Some(frame) = target.main_frame() {
            frame.load_url(Some(&cs(&url)));
        }
    });
}

fn on_cdp_event(browser: &Browser, msg: &Value) {
    match msg["method"].as_str() {
        Some("Target.attachedToTarget") => {
            let params = &msg["params"];
            let (Some(session), Some(kind)) = (
                params["sessionId"].as_str(),
                params["targetInfo"]["type"].as_str(),
            ) else {
                return;
            };
            let url = params["targetInfo"]["url"].as_str().unwrap_or_default();
            let url = url.split_once("//").map_or(url, |(_, rest)| rest);
            println!(
                "[s4] attached to {kind} {:.60} (parent session: {})",
                url,
                msg["sessionId"].is_string()
            );
            let send = |method: &'static str, params: Value| {
                let label = format!("{kind} {method}");
                cdp::send(browser, Some(session), method, params, move |reply| {
                    if let Some(error) = reply.get("error") {
                        println!("[s4]   {label}: ERROR {}", error["message"]);
                    } else if arg("verbose").is_some() {
                        println!("[s4]   {label}: ok");
                    }
                });
            };
            if kind == "iframe" || kind == "page" {
                // A frame in another process is its own target: it needs the script and its
                // own auto-attach (for workers it starts) all over again.
                send("Page.enable", json!({}));
                send(
                    "Target.setAutoAttach",
                    json!({ "autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true }),
                );
                send(
                    "Page.addScriptToEvaluateOnNewDocument",
                    json!({ "source": CDP_JS, "runImmediately": true }),
                );
            } else {
                send("Runtime.evaluate", json!({ "expression": WORKER_JS }));
            }
            if arg("forward").is_some() {
                for (method, params) in overrides() {
                    send(method, params);
                }
            }
            send("Runtime.runIfWaitingForDebugger", json!({}));
        }
        Some("Target.detachedFromTarget") | Some("Page.frameNavigated") => {}
        _ => {}
    }
}

// ---------------------------------------------------------------------------------------------
// Browser process: requests. Who sees worker scripts, and can a filter prepend to them?

fn worker_kind(request: &Request) -> Option<&'static str> {
    let kind = request.resource_type();
    if kind == ResourceType::WORKER {
        Some("worker")
    } else if kind == ResourceType::SHARED_WORKER {
        Some("shared_worker")
    } else if kind == ResourceType::SERVICE_WORKER {
        Some("service_worker")
    } else {
        None
    }
}

fn pick_handler(
    level: &str,
    browser: Option<&mut Browser>,
    request: Option<&mut Request>,
) -> Option<ResourceRequestHandler> {
    let request = request?;
    let url = us(&request.url());
    let path = url.rsplit('/').next().unwrap_or_default().to_owned();
    let kind = worker_kind(request);
    if kind.is_some() || path.starts_with("from") || path.contains(".js") {
        println!(
            "[s4] {level} handler sees {path} type={} ({}) has_browser={}",
            kind.unwrap_or("other"),
            request.resource_type().get_raw(),
            browser.is_some(),
        );
    }
    kind.map(|_| WorkerScripts::new())
}

pub fn request_handler() -> Option<RequestHandler> {
    Some(ClientRequests::new())
}

wrap_request_handler! {
    struct ClientRequests;

    impl RequestHandler {
        fn resource_request_handler(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _is_navigation: i32,
            _is_download: i32,
            _request_initiator: Option<&CefString>,
            _disable_default_handling: Option<&mut i32>,
        ) -> Option<ResourceRequestHandler> {
            pick_handler("client", browser, request)
        }
    }
}

wrap_request_context_handler! {
    struct ContextRequests;

    impl RequestContextHandler {
        fn resource_request_handler(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _is_navigation: i32,
            _is_download: i32,
            _request_initiator: Option<&CefString>,
            _disable_default_handling: Option<&mut i32>,
        ) -> Option<ResourceRequestHandler> {
            pick_handler("context", browser, request)
        }
    }
}

wrap_resource_request_handler! {
    struct WorkerScripts;

    impl ResourceRequestHandler {
        fn on_before_resource_load(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            _callback: Option<&mut Callback>,
        ) -> ReturnValue {
            ReturnValue::CONTINUE
        }

        fn resource_response_filter(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            _response: Option<&mut Response>,
        ) -> Option<ResponseFilter> {
            Some(Prepend::new(Arc::new(Mutex::new(FILTER_JS.as_bytes().to_vec()))))
        }
    }
}

// Streaming filter: first hands out the prefix, then copies the body through.
wrap_response_filter! {
    struct Prepend {
        prefix: Arc<Mutex<Vec<u8>>>,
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
            let mut prefix = self.prefix.lock().unwrap();
            let head = prefix.len().min(out.len());
            out[..head].copy_from_slice(&prefix[..head]);
            prefix.drain(..head);
            let input = data_in.map(|data| data.as_slice()).unwrap_or_default();
            let body = input.len().min(out.len() - head);
            out[head..head + body].copy_from_slice(&input[..body]);
            *read = body;
            *written = head + body;
            ResponseFilterStatus::DONE
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Browser process: the permission prompt. Renegade answers it itself (here: always yes).

pub fn permission_handler() -> PermissionHandler {
    Permissions::new()
}

wrap_permission_handler! {
    struct Permissions;

    impl PermissionHandler {
        fn on_show_permission_prompt(
            &self,
            _browser: Option<&mut Browser>,
            _prompt_id: u64,
            requesting_origin: Option<&CefString>,
            requested_permissions: u32,
            callback: Option<&mut PermissionPromptCallback>,
        ) -> i32 {
            let origin = requesting_origin.map(CefString::to_string).unwrap_or_default();
            println!("[s4] permission prompt from {origin}, permission bits {requested_permissions:#x}: accepting");
            if let Some(callback) = callback {
                callback.cont(PermissionRequestResult::ACCEPT);
            }
            1
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Renderer process: run the script as soon as a frame's V8 context exists.

static SCRIPTS: Mutex<Option<HashMap<i32, String>>> = Mutex::new(None);

pub fn render_process_handler() -> RenderProcessHandler {
    Render::new()
}

wrap_render_process_handler! {
    struct Render;

    impl RenderProcessHandler {
        fn on_browser_created(&self, browser: Option<&mut Browser>, extra_info: Option<&mut DictionaryValue>) {
            let (Some(browser), Some(extra_info)) = (browser, extra_info) else { return };
            if extra_info.has_key(Some(&cs(EXTRA_KEY))) != 0 {
                let script = us(&extra_info.string(Some(&cs(EXTRA_KEY))));
                SCRIPTS.lock().unwrap().get_or_insert_default().insert(browser.identifier(), script);
            }
        }

        fn on_context_created(&self, browser: Option<&mut Browser>, frame: Option<&mut Frame>, context: Option<&mut V8Context>) {
            let (Some(browser), Some(context)) = (browser, context) else { return };
            let script = SCRIPTS.lock().unwrap().as_ref().and_then(|scripts| scripts.get(&browser.identifier()).cloned());
            let Some(mut script) = script else { return };
            // M3 (slice 3): what the renderer knows at this moment about where the frame is,
            // for per-site values: the frame's own URL, the tab's main frame (in a cross-site
            // frame's process too?) and the parent frame.
            let url = |f: Option<Frame>| f.map(|f| us(&f.url()));
            // The origins of the frame's ancestors, the top one last, as the renderer knows them
            // at this moment (before any of the page's scripts).
            let (mut value, mut thrown) = (None, None);
            context.eval(Some(&cs("Array.from(location.ancestorOrigins).join(' ')")), Some(&cs("renegade://inject/ancestors.js")), 1, Some(&mut value), Some(&mut thrown));
            let ancestors = value.map(|v| us(&v.string_value()));
            let seen = json!({
                "frame": frame.as_ref().map(|f| us(&f.url())),
                "frameIsMain": frame.as_ref().map(|f| f.is_main() != 0),
                "main": url(browser.main_frame()),
                "parent": frame.as_ref().and_then(|f| url(f.parent())),
                "ancestorOrigins": ancestors,
            });
            script.push_str(&format!("self.__renegade_renderer.seen = {seen};"));
            let (mut value, mut exception) = (None, None);
            context.eval(Some(&cs(&script)), Some(&cs("renegade://inject/identity.js")), 1, Some(&mut value), Some(&mut exception));
            if let Some(exception) = exception {
                eprintln!("[s4 renderer] injected script threw: {}", us(&exception.message()));
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The probe site.

fn serve(req: &Req) -> Resp {
    // What the server was told about the client, per resource.
    if !matches!(req.path.as_str(), "/seen" | "/favicon.ico") {
        SEEN.lock().unwrap().push(json!({
            "path": format!("{}{}", req.path, req.q("from").map(|from| format!(" from {from}")).unwrap_or_default()),
            "host": req.header("Host").unwrap_or_default().split(':').next(),
            "user-agent": req.header("User-Agent"),
            "sec-ch-ua": req.header("Sec-CH-UA"),
            "sec-ch-ua-platform": req.header("Sec-CH-UA-Platform"),
            "accept-language": req.header("Accept-Language"),
        }));
    }
    let port = PORT.load(Relaxed).to_string();
    match req.path.as_str() {
        "/s4.html" => Resp::html(include_str!("pages/s4.html").replace("{{port}}", &port)),
        "/frame.html" => Resp::html(include_str!("pages/s4-frame.html").replace("{{port}}", &port)),
        "/probe.js" => {
            Resp::js(include_str!("pages/s4-probe.js")).header("Access-Control-Allow-Origin", "*")
        }
        "/worker.js" | "/sw.js" => {
            Resp::js(include_str!("pages/s4-worker.js").replace("{{port}}", &port))
        }
        // M3: a module worker and the module it imports, which runs first.
        "/worker-module.js" => Resp::js(
            "import { firstInDep } from './dep.js';
             const first = { worker: self.__renegade_worker || null, filter: self.__renegade_filter || null };
             self.onmessage = event => event.ports[0].postMessage({ first, firstInDep });
",
        ),
        "/dep.js" => Resp::js(
            "export const firstInDep = { worker: self.__renegade_worker || null, filter: self.__renegade_filter || null };
",
        ),
        "/from" => Resp::new("text/plain", "ok")
            .header("Cache-Control", "no-store")
            .header("Access-Control-Allow-Origin", "*"),
        "/seen" => Resp::json(json!(*SEEN.lock().unwrap()).to_string()),
        _ => {
            let mut resp = Resp::new("text/plain", "not found");
            resp.status = 404;
            resp
        }
    }
}

/// Called from the main-frame load handler: optional visit to a public fingerprint test page.
pub fn on_load_end(browser: &Browser, url: &str) {
    let shots = std::env::current_dir().unwrap().join("target/shots");
    if url.contains("/s4.html") && arg("creep").is_some() {
        // Give the local probe time to finish, then move on.
        let browser = browser.clone();
        after(9000, move || {
            if let Some(frame) = browser.main_frame() {
                frame.load_url(Some(&cs(CREEP_URL)));
            }
        });
    } else if url.starts_with(CREEP_URL) {
        let browser = browser.clone();
        after(30000, move || {
            let again = browser.clone();
            cdp::eval(&browser, "document.body.innerText", move |text| {
                let text = text.as_str().unwrap_or_default();
                let saved = std::fs::write(shots.join("s4-creep.txt"), text).is_ok();
                println!(
                    "[s4] fingerprint page text: {} chars, saved={saved}",
                    text.len()
                );
                cdp::screenshot(&again, shots.join("s4-creep.png"), || println!("[s4] done"));
            });
        });
    }
}
