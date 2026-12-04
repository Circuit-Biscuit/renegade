//! DevTools protocol commands to a tab's page ([`renegade_engine::Engine::devtools`]): raw
//! messages through `BrowserHost::send_dev_tools_message`, answers through a message observer
//! registered on the tab the first time it is asked something (spikes S4 and S8). UI thread only.
//!
//! Every DevTools message the engine sends a tab, from any module (this one, `identity`, the
//! hiding of unshown tabs), takes its number from [`message_id`]: each observer on a tab sees
//! every answer, so two modules counting alike would take each other's answers (S4). An answer is never handled inside the observer's callback, which
//! may not send another DevTools message (Chromium CHECKs): it is posted.
//!
//! Also through a tab: a script in an extension's service worker
//! ([`renegade_engine::Engine::extension_worker`]). A page's session sees every target in the
//! browser (S5): the worker is the one of the extension's pages in the tab's own context, reached
//! with `Target.attachToTarget` (flattened: its messages carry the session's id) and left again.
//! A worker Chromium stopped (MV3: after about 30 s idle) has no target: it is started first with
//! `ServiceWorker.startWorker` for the extension's scope, on the tab's own session, so in the
//! tab's own context (D116).

use crate::{emit, post, post_delayed};
use cef::*;
use renegade_engine::{EngineEvent, ViewId};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::atomic::{AtomicI32, Ordering},
};

static LAST_MESSAGE: AtomicI32 = AtomicI32::new(0);

/// The number of the next DevTools message to any tab, never one given before.
pub fn message_id() -> i32 {
    LAST_MESSAGE.fetch_add(1, Ordering::Relaxed) + 1
}

/// What an answer is for.
enum Waiting {
    /// The app's [`renegade_engine::Engine::devtools`] command, by its id.
    App(u64),
    /// No one: the answer is dropped.
    Nobody,
    /// A step of a script for an extension's service worker.
    Worker(Box<WorkerAsk>, Step),
}

struct WorkerAsk {
    id: u64,
    view: ViewId,
    host: BrowserHost,
    extension: String,
    expression: String,
}

enum Step {
    /// `Target.getTargetInfo`: the tab's own context.
    Context,
    /// `Target.getTargets`: the worker, in that context; how many times it was looked for.
    Targets(String, u32),
    /// `ServiceWorker.startWorker`: the worker was not running (in that context).
    Wake(String),
    /// `Target.attachToTarget`: the session.
    Attach,
    /// `Runtime.evaluate`, in the session.
    Evaluate(String),
}

#[derive(Default)]
struct State {
    /// Our message number → what it is for.
    pending: HashMap<i32, Waiting>,
    /// Each asked tab's observer; dropping the registration removes it.
    observers: HashMap<ViewId, Registration>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// Sends `method` with `params` to `host`'s page (`session`: one of its flattened sessions), the
/// answer going to `waiting`. False if it was not sent.
fn message(
    view: ViewId,
    host: &BrowserHost,
    session: Option<&str>,
    method: &str,
    params: Value,
    waiting: Waiting,
) -> bool {
    let number = message_id();
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if !s.observers.contains_key(&view)
            && let Some(registration) =
                host.add_dev_tools_message_observer(Some(&mut Observer::new()))
        {
            s.observers.insert(view, registration);
        }
        s.pending.insert(number, waiting);
    });
    let mut message = json!({ "id": number, "method": method, "params": params });
    if let Some(session) = session {
        message["sessionId"] = json!(session);
    }
    let sent = host.send_dev_tools_message(Some(message.to_string().as_bytes())) != 0;
    if !sent {
        STATE.with(|s| s.borrow_mut().pending.remove(&number));
    }
    sent
}

/// Sends `method` with `params` (JSON; anything else is sent as `{}`) to `host`'s page, the
/// answer coming back as [`EngineEvent::DevTools`] with `id`.
pub fn send(view: ViewId, host: &BrowserHost, id: u64, method: &str, params: &str) {
    let params: Value = serde_json::from_str(params).unwrap_or_else(|_| json!({}));
    if !message(view, host, None, method, params, Waiting::App(id)) {
        emit(EngineEvent::DevTools {
            id,
            result: Err("not sent".into()),
        });
    }
}

/// Evaluates `expression` in extension `extension`'s service worker in the context of `view`'s
/// page, awaiting a promise; its value as JSON comes back as [`EngineEvent::DevTools`] with `id`.
pub fn extension_worker(
    view: ViewId,
    host: &BrowserHost,
    id: u64,
    extension: &str,
    expression: &str,
) {
    let ask = Box::new(WorkerAsk {
        id,
        view,
        host: host.clone(),
        extension: extension.to_owned(),
        expression: expression.to_owned(),
    });
    next(ask, Step::Context, None, json!({}));
}

/// Sends a worker script's `step` (in `session`, if any) with `params`.
fn next(ask: Box<WorkerAsk>, step: Step, session: Option<&str>, params: Value) {
    let method = match step {
        Step::Context => "Target.getTargetInfo",
        Step::Targets(..) => "Target.getTargets",
        Step::Wake(_) => "ServiceWorker.startWorker",
        Step::Attach => "Target.attachToTarget",
        Step::Evaluate(_) => "Runtime.evaluate",
    };
    let (view, host, id) = (ask.view, ask.host.clone(), ask.id);
    if !message(
        view,
        &host,
        session,
        method,
        params,
        Waiting::Worker(ask, step),
    ) {
        emit(EngineEvent::DevTools {
            id,
            result: Err("not sent".into()),
        });
    }
}

/// The id of the service worker of extension `extension` among `targets` (a `Target.getTargets`
/// answer) in browser context `context`.
fn worker_of(targets: &Value, context: &str, extension: &str) -> Option<String> {
    let prefix = format!("chrome-extension://{extension}/");
    let targets = targets["targetInfos"].as_array()?;
    let worker = targets.iter().find(|t| {
        t["type"] == "service_worker"
            && t["browserContextId"] == context
            && t["url"].as_str().is_some_and(|u| u.starts_with(&prefix))
    })?;
    worker["targetId"].as_str().map(str::to_owned)
}

/// How often, and how far apart, a woken worker is looked for: started, its target shows up
/// when its script runs (at once in the probe; a new extension process takes longer).
const LOOKS: u32 = 20;
const LOOK_MS: i64 = 100;

/// What follows a `Target.getTargets` answer, the worker looked for `looks` times so far.
#[derive(Debug, PartialEq)]
enum AfterTargets {
    Attach(String),
    Wake,
    LookAgain,
    NotRunning,
}

fn after_targets(worker: Option<String>, looks: u32) -> AfterTargets {
    match worker {
        Some(target) => AfterTargets::Attach(target),
        None if looks == 1 => AfterTargets::Wake,
        None if looks < LOOKS => AfterTargets::LookAgain,
        None => AfterTargets::NotRunning,
    }
}

/// The next step of a worker script, from the answer to the last one.
fn worker_step(ask: Box<WorkerAsk>, step: Step, result: Result<Value, String>) {
    let id = ask.id;
    let fail = |error: String| {
        emit(EngineEvent::DevTools {
            id,
            result: Err(error),
        })
    };
    if let Step::Wake(context) = step {
        // Off again, whatever the answer; a refused start shows as a worker never found.
        let (view, host) = (ask.view, ask.host.clone());
        message(
            view,
            &host,
            None,
            "ServiceWorker.disable",
            json!({}),
            Waiting::Nobody,
        );
        if let Err(error) = result {
            return fail(format!(
                "the extension's worker could not be started: {error}"
            ));
        }
        return next(ask, Step::Targets(context, 2), None, json!({}));
    }
    let result = match result {
        Ok(result) => result,
        Err(error) => return fail(error),
    };
    match step {
        Step::Context => match result["targetInfo"]["browserContextId"].as_str() {
            Some(context) => next(ask, Step::Targets(context.to_owned(), 1), None, json!({})),
            None => fail("the tab has no context".into()),
        },
        Step::Targets(context, looks) => {
            match after_targets(worker_of(&result, &context, &ask.extension), looks) {
                AfterTargets::Attach(target) => {
                    let params = json!({ "targetId": target, "flatten": true });
                    next(ask, Step::Attach, None, params);
                }
                AfterTargets::Wake => {
                    // The domain must be on for `startWorker`; it answers before the worker runs.
                    let (view, host) = (ask.view, ask.host.clone());
                    message(
                        view,
                        &host,
                        None,
                        "ServiceWorker.enable",
                        json!({}),
                        Waiting::Nobody,
                    );
                    let scope = format!("chrome-extension://{}/", ask.extension);
                    next(ask, Step::Wake(context), None, json!({ "scopeURL": scope }));
                }
                AfterTargets::LookAgain => post_delayed(ThreadId::UI, LOOK_MS, move || {
                    next(ask, Step::Targets(context, looks + 1), None, json!({}));
                }),
                AfterTargets::NotRunning => {
                    fail("the extension's worker is not running and did not start".into())
                }
            }
        }
        Step::Wake(_) => {} // answered above
        Step::Attach => match result["sessionId"].as_str() {
            Some(session) => {
                let params = json!({
                    "expression": ask.expression,
                    "awaitPromise": true,
                    "returnByValue": true,
                    "silent": true,
                });
                next(
                    ask,
                    Step::Evaluate(session.to_owned()),
                    Some(session),
                    params,
                );
            }
            None => fail("not attached".into()),
        },
        Step::Evaluate(session) => {
            // Left at once; the answer to that is no one's.
            let params = json!({ "sessionId": session });
            let (view, host) = (ask.view, &ask.host);
            message(
                view,
                host,
                None,
                "Target.detachFromTarget",
                params,
                Waiting::Nobody,
            );
            let result = match &result["exceptionDetails"] {
                Value::Null => Ok(result["result"]["value"].to_string()),
                details => Err(details["exception"]["description"]
                    .as_str()
                    .or(details["text"].as_str())
                    .unwrap_or("the script failed")
                    .to_owned()),
            };
            emit(EngineEvent::DevTools { id, result });
        }
    }
}

/// The tab is gone: its observer goes, and nothing it was asked will be answered.
pub fn tab_closed(view: ViewId) {
    STATE.with(|s| s.borrow_mut().observers.remove(&view));
}

fn answer(message: Value) {
    let Some(number) = message["id"].as_i64().and_then(|n| i32::try_from(n).ok()) else {
        return;
    };
    let Some(waiting) = STATE.with(|s| s.borrow_mut().pending.remove(&number)) else {
        return;
    };
    let result = match message.get("error") {
        Some(error) => Err(error["message"].as_str().unwrap_or("error").to_owned()),
        None => Ok(message["result"].clone()),
    };
    match waiting {
        Waiting::Nobody => {}
        Waiting::App(id) => emit(EngineEvent::DevTools {
            id,
            result: result.map(|r| r.to_string()),
        }),
        Waiting::Worker(ask, step) => worker_step(ask, step, result),
    }
}

wrap_dev_tools_message_observer! {
    struct Observer;

    impl DevToolsMessageObserver {
        fn on_dev_tools_message(&self, _browser: Option<&mut Browser>, message: Option<&[u8]>) -> i32 {
            let Some(message) = message.and_then(|m| serde_json::from_slice::<Value>(m).ok()) else {
                return 0;
            };
            // Events (no id) are not ours to handle.
            if message.get("id").is_none() {
                return 0;
            }
            post(move || answer(message));
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AfterTargets, LOOKS, after_targets, message_id, worker_of};

    /// A worker that is not running is started once, then looked for until it shows or the
    /// looks run out (D116).
    #[test]
    fn a_stopped_worker_is_woken_once_then_looked_for() {
        let found = || Some("ours".to_owned());
        assert_eq!(
            after_targets(found(), 1),
            AfterTargets::Attach("ours".into())
        );
        assert_eq!(after_targets(None, 1), AfterTargets::Wake);
        assert_eq!(after_targets(None, 2), AfterTargets::LookAgain);
        assert_eq!(
            after_targets(found(), 5),
            AfterTargets::Attach("ours".into())
        );
        assert_eq!(after_targets(None, LOOKS - 1), AfterTargets::LookAgain);
        assert_eq!(after_targets(None, LOOKS), AfterTargets::NotRunning);
    }
    use serde_json::json;

    /// The worker is the extension's, in the tab's own context: a page's session sees every
    /// persona's (S5).
    #[test]
    fn the_worker_is_the_extensions_in_the_tabs_context() {
        let id = "abcdefghijklmnopabcdefghijklmnop";
        let targets = json!({ "targetInfos": [
            { "type": "service_worker", "browserContextId": "B", "url": format!("chrome-extension://{id}/sw.js"), "targetId": "other-persona" },
            { "type": "page", "browserContextId": "A", "url": format!("chrome-extension://{id}/popup.html"), "targetId": "popup" },
            { "type": "service_worker", "browserContextId": "A", "url": "https://example.org/sw.js", "targetId": "site" },
            { "type": "service_worker", "browserContextId": "A", "url": format!("chrome-extension://{id}/sw.js"), "targetId": "ours" },
        ]});
        assert_eq!(worker_of(&targets, "A", id).as_deref(), Some("ours"));
        assert_eq!(worker_of(&targets, "C", id), None);
        assert_eq!(
            worker_of(&targets, "A", "ponmlkjihgfedcbaponmlkjihgfedcba"),
            None
        );
    }
    use std::collections::HashSet;

    /// Every module that sends a tab DevTools messages numbers them with [`message_id`], so no
    /// two share a number, whichever thread asks.
    #[test]
    fn devtools_message_ids_never_repeat_across_the_modules() {
        let sources = [
            ("devtools.rs", include_str!("devtools.rs")),
            ("identity.rs", include_str!("identity.rs")),
            ("lib.rs", include_str!("lib.rs")),
        ];
        // Each module's own code (not its tests) numbers each message it sends with message_id.
        for (name, source) in sources {
            let code = source.split("#[cfg(test)]").next().unwrap_or_default();
            let sends = code.matches(".send_dev_tools_message(").count()
                + code.matches(".execute_dev_tools_method(").count();
            let numbered = code.matches("message_id(),").count()
                + code.matches("= message_id();").count()
                + code.matches("devtools::message_id();").count();
            assert!(
                sends > 0 && numbered == sends,
                "{name}: {sends} sent, {numbered} numbered"
            );
        }
        let threads: Vec<_> = (0..4)
            .map(|_| std::thread::spawn(|| (0..1_000).map(|_| message_id()).collect::<Vec<_>>()))
            .collect();
        let ids: Vec<i32> = threads
            .into_iter()
            .flat_map(|t| t.join().unwrap())
            .collect();
        assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len());
        assert!(ids.iter().all(|&id| id > 0));
    }
}
