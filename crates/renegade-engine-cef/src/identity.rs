//! Identity layer 1 (docs/specs/personas.md, "How it is implemented"; S4, D41): the engine's own
//! overrides, sent with the DevTools protocol to a tab's page before each top-level navigation
//! starts, and to every cross-site frame and worker the page starts, which DevTools holds at start
//! until it has them. One session per tab, through `BrowserHost::send_dev_tools_message`, its
//! message ids from [`crate::devtools::message_id`], shared with every other DevTools message.
//!
//! A tab is made blank, and loads its first page only once its session is set up (S4: what must
//! be in place before a document runs has to be there before its navigation starts): otherwise the
//! first page may run before its overrides arrive, and a worker started while auto-attach was
//! being set up may be held without the engine ever hearing of it. Every target that arrives held
//! at start is let go, whatever happens: a frame or worker left waiting would hang its page.
//!
//! The overrides are worked out here, from the tab's identity key and the page's address, by the
//! app's function ([`OverridesFn`]): synchronously, as a navigation starts, with no round trip to
//! the app.

use super::{cs, post, with};
use cef::*;
use log::{debug, warn};
use renegade_engine::{Overrides, ViewId};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    sync::OnceLock,
};

/// The app's function: the overrides of a page at `page` (its top-level address) for a tab whose
/// persona's identity key is `identity` ([`renegade_engine::ViewOptions::identity`]).
pub type OverridesFn = fn(identity: &str, page: &str) -> Overrides;

pub(crate) static OVERRIDES: OnceLock<OverridesFn> = OnceLock::new();

#[derive(Default)]
struct Sessions {
    /// One observer per tab, kept while the tab lives (dropping it removes the observer).
    observers: HashMap<ViewId, Registration>,
    /// What each tab's page was last given.
    sent: HashMap<ViewId, Overrides>,
    /// Workers let go with a breakpoint before their first script, which their identity script
    /// waits for: by tab and session.
    workers: HashSet<(ViewId, String)>,
}

thread_local! {
    static SESSIONS: RefCell<Sessions> = RefCell::default();
}

/// Frames and workers the target starts arrive as targets of their own, held until we let them go.
fn auto_attach() -> Value {
    json!({ "autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true })
}

/// Chrome's preference for the languages pages are told.
const LANGUAGES: &str = "intl.accept_languages";

fn send(browser: &Browser, session: Option<&str>, method: &str, params: Value) {
    let id = crate::devtools::message_id();
    let mut message = json!({ "id": id, "method": method, "params": params });
    if let Some(session) = session {
        message["sessionId"] = json!(session);
    }
    let sent = browser.host().map_or(0, |host| {
        host.send_dev_tools_message(Some(message.to_string().as_bytes()))
    });
    if sent == 0 {
        warn!("could not send {method} to a tab");
    }
}

/// The machine's own core count, which a page is told where nothing is overridden.
fn real_cores() -> u32 {
    std::thread::available_parallelism().map_or(1, |n| n.get() as u32)
}

/// The overrides of `view`'s page at `page`.
fn overrides(view: ViewId, page: &str) -> Overrides {
    let identity = with(|s| s.tab_mut(view).map(|t| t.identity.clone()))
        .flatten()
        .unwrap_or_default();
    match (OVERRIDES.get(), identity.is_empty()) {
        (Some(f), false) => f(&identity, page),
        _ => Overrides::default(),
    }
}

/// Sends `overrides` to a target: the tab's page (`session` none) or a frame or worker (which
/// has no location: `frame` false). A page that had overrides and gets none gets the real values
/// back (`reset`).
fn apply(
    browser: &Browser,
    session: Option<&str>,
    overrides: &Overrides,
    reset: bool,
    frame: bool,
) {
    if overrides.cores.is_some() || reset {
        let cores = overrides.cores.unwrap_or_else(real_cores);
        send(
            browser,
            session,
            "Emulation.setHardwareConcurrencyOverride",
            json!({ "hardwareConcurrency": cores }),
        );
    }
    match overrides.location {
        Some((latitude, longitude)) if frame => send(
            browser,
            session,
            "Emulation.setGeolocationOverride",
            json!({ "latitude": latitude, "longitude": longitude, "accuracy": LOCATION_ACCURACY }),
        ),
        None if frame && reset => send(
            browser,
            session,
            "Emulation.clearGeolocationOverride",
            json!({}),
        ),
        _ => {}
    }
}

/// How sure the made-up location says it is, in metres: a phone's, outdoors.
const LOCATION_ACCURACY: f64 = 30.0;

/// A persona's languages: the user's first only (docs/specs/personas.md, "What sites are told":
/// `navigator.languages` and `Accept-Language` without the long tail), for the persona's request
/// context, which gives it to every frame and worker. The user's languages are the global
/// context's; empty (CEF's own default) if it has none yet.
pub(crate) fn first_language() -> String {
    let languages = request_context_get_global_context()
        .and_then(|global| global.preference(Some(&cs(LANGUAGES))))
        .map(|value| CefString::from(&value.string()).to_string())
        .unwrap_or_default();
    debug!("identity: the user's languages are {languages:?}");
    languages
        .split(',')
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned()
}

/// A tab's browser exists, blank: its session is set up, its first page gets its overrides, and
/// then loads.
pub(crate) fn attach(view: ViewId, browser: &Browser, first: String) {
    let observer = browser
        .host()
        .and_then(|host| host.add_dev_tools_message_observer(Some(&mut Observer::new(view))));
    match observer {
        Some(observer) => {
            SESSIONS.with_borrow_mut(|s| s.observers.insert(view, observer));
            send(browser, None, "Target.setAutoAttach", auto_attach());
        }
        None => warn!("no DevTools session for tab {view:?}: no identity overrides there"),
    }
    // Posted: not from inside CEF's creation callback.
    let browser = browser.clone();
    post(move || {
        navigating(view, &browser, &first);
        if let Some(frame) = browser.main_frame() {
            frame.load_url(Some(&cs(&first)));
        }
    });
}

/// A tab's browser is gone.
pub(crate) fn detach(view: ViewId) {
    SESSIONS.with_borrow_mut(|s| {
        s.observers.remove(&view);
        s.sent.remove(&view);
        s.workers.retain(|(v, _)| *v != view);
    });
}

/// A top-level navigation of `view` to `url` is about to start: its page gets that site's
/// overrides first.
pub(crate) fn navigating(view: ViewId, browser: &Browser, url: &str) {
    let now = overrides(view, url);
    let before = SESSIONS.with_borrow_mut(|s| s.sent.insert(view, now.clone()));
    if before.as_ref() != Some(&now) {
        let reset = before.is_some_and(|b| b != Overrides::default());
        apply(browser, None, &now, reset, true);
    }
}

/// `view`'s overrides may have changed without a navigation (the app answered a question): its
/// page gets them again, if they did.
pub(crate) fn refresh(view: ViewId, browser: &Browser) {
    let page = browser
        .main_frame()
        .map(|frame| CefString::from(&frame.url()).to_string())
        .unwrap_or_default();
    navigating(view, browser, &page);
}

/// A frame or worker of `view`'s page arrived, held at start: it gets the page's overrides, a
/// frame its own auto-attach (for the workers it starts), and then goes on. A worker also gets a
/// breakpoint before its first script, where it gets the identity script (layer 2; a frame has
/// it from the renderer hook): held at start, a worker's context lacks what a secure context
/// adds to it (WebGPU), which it has by its first script.
fn attached(view: ViewId, browser: &Browser, session: &str, kind: &str) {
    let page = browser
        .main_frame()
        .map(|frame| CefString::from(&frame.url()).to_string())
        .unwrap_or_default();
    let now = overrides(view, &page);
    debug!("identity: a {kind} of tab {view:?} attached");
    if kind == "iframe" {
        send(
            browser,
            Some(session),
            "Target.setAutoAttach",
            auto_attach(),
        );
    }
    apply(browser, Some(session), &now, false, kind == "iframe");
    if matches!(kind, "worker" | "service_worker") && !now.script.is_empty() {
        SESSIONS.with_borrow_mut(|s| s.workers.insert((view, session.to_owned())));
        send(browser, Some(session), "Debugger.enable", json!({}));
        send(
            browser,
            Some(session),
            "Debugger.setInstrumentationBreakpoint",
            json!({ "instrumentation": "beforeScriptExecution" }),
        );
    }
    send(
        browser,
        Some(session),
        "Runtime.runIfWaitingForDebugger",
        json!({}),
    );
}

/// A worker of `view`'s page stopped before its first script: it gets the identity script, and
/// goes on without the debugger.
fn paused(view: ViewId, browser: &Browser, session: &str) {
    let waiting = SESSIONS.with_borrow_mut(|s| s.workers.remove(&(view, session.to_owned())));
    if !waiting {
        return;
    }
    let page = browser
        .main_frame()
        .map(|frame| CefString::from(&frame.url()).to_string())
        .unwrap_or_default();
    let script = overrides(view, &page).script;
    if !script.is_empty() {
        send(
            browser,
            Some(session),
            "Runtime.evaluate",
            json!({ "expression": script, "silent": true }),
        );
    }
    send(browser, Some(session), "Debugger.resume", json!({}));
    send(browser, Some(session), "Debugger.disable", json!({}));
}

wrap_dev_tools_message_observer! {
    struct Observer {
        view: ViewId,
    }

    impl DevToolsMessageObserver {
        fn on_dev_tools_message(&self, browser: Option<&mut Browser>, message: Option<&[u8]>) -> i32 {
            let (Some(browser), Some(message)) = (browser, message) else {
                return 0;
            };
            let Ok(message) = serde_json::from_slice::<Value>(message) else {
                return 0;
            };
            if let Some(error) = message.get("error") {
                debug!("identity: DevTools refused message {}: {error}", message["id"]);
                return 1;
            }
            if message["method"] == "Debugger.paused" {
                if let Some(session) = message["sessionId"].as_str() {
                    let (view, browser, session) = (self.view, browser.clone(), session.to_owned());
                    post(move || paused(view, &browser, &session));
                }
                return 1;
            }
            if message["method"] != "Target.attachedToTarget" {
                return 1;
            }
            let params = &message["params"];
            let (Some(session), Some(kind)) = (params["sessionId"].as_str(), params["targetInfo"]["type"].as_str()) else {
                return 1;
            };
            // An extension's worker the engine reached through this tab (`devtools`): identity
            // is for pages, not for extensions.
            let url = params["targetInfo"]["url"].as_str().unwrap_or_default();
            if kind == "service_worker" && url.starts_with("chrome-extension://") {
                return 1;
            }
            // Not from inside this callback: sending a message here re-enters CEF's observer
            // list, which Chromium forbids (S4, surprise 3).
            let (view, browser, session, kind) = (self.view, browser.clone(), session.to_owned(), kind.to_owned());
            post(move || attached(view, &browser, &session, &kind));
            1
        }
    }
}
