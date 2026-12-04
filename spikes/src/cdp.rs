//! Chrome DevTools Protocol over `BrowserHost::send_dev_tools_message`, UI thread only.
//!
//! Raw JSON messages are used instead of `execute_dev_tools_method` because they need no
//! `DictionaryValue` building and can carry a `sessionId` for child targets (workers, iframes).

use crate::{after, cs, us};
use cef::*;
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    rc::Rc,
};

type Reply = Box<dyn FnOnce(Value)>;
type EventFn = Rc<dyn Fn(&Browser, &Value)>;

#[derive(Default)]
struct State {
    next_id: i32,
    pending: HashMap<i32, Reply>,
    registrations: Vec<Registration>,
    inbox: VecDeque<(Browser, Value)>,
    on_event: Option<EventFn>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

wrap_dev_tools_message_observer! {
    struct Observer;

    impl DevToolsMessageObserver {
        fn on_dev_tools_message(
            &self,
            browser: Option<&mut Browser>,
            message: Option<&[u8]>,
        ) -> i32 {
            let (Some(browser), Some(message)) = (browser, message) else { return 0 };
            let Ok(msg) = serde_json::from_slice::<Value>(message) else { return 0 };
            // Do not handle it here. A handler that sends another DevTools message from
            // inside this callback re-enters CEF's observer list, which Chromium forbids
            // (CHECK in base/observer_list.h). Queue it and handle it from a fresh task.
            STATE.with(|s| s.borrow_mut().inbox.push_back((browser.clone(), msg)));
            after(0, drain);
            1
        }
    }
}

fn drain() {
    while let Some((browser, msg)) = STATE.with(|s| s.borrow_mut().inbox.pop_front()) {
        if let Some(id) = msg.get("id").and_then(Value::as_i64) {
            let reply = STATE.with(|s| s.borrow_mut().pending.remove(&(id as i32)));
            if let Some(reply) = reply {
                reply(msg);
            }
        } else {
            let on_event = STATE.with(|s| s.borrow().on_event.clone());
            if let Some(on_event) = on_event {
                on_event(&browser, &msg);
            }
        }
    }
}

/// Start receiving DevTools replies and events for `browser`. Call once per browser.
pub fn attach(browser: &Browser) {
    let registration = browser
        .host()
        .and_then(|host| host.add_dev_tools_message_observer(Some(&mut Observer::new())));
    // Dropping the Registration would remove the observer again.
    STATE.with(|s| s.borrow_mut().registrations.extend(registration));
}

/// Receive every protocol event (the whole message: `method`, `params`, maybe `sessionId`).
pub fn on_event(f: impl Fn(&Browser, &Value) + 'static) {
    STATE.with(|s| s.borrow_mut().on_event = Some(Rc::new(f)));
}

/// Send one protocol method. `reply` gets the whole answer: `{"id", "result"}` or `{"id", "error"}`.
pub fn send(
    browser: &Browser,
    session: Option<&str>,
    method: &str,
    params: Value,
    reply: impl FnOnce(Value) + 'static,
) {
    let id = STATE.with(|s| {
        let mut s = s.borrow_mut();
        // execute_dev_tools_method numbers its own messages from 1 when given id 0, and a
        // clash is rejected ("Duplicate `id`"), so this counter stays well away from that.
        s.next_id += 1;
        let id = 1000 + s.next_id;
        s.pending.insert(id, Box::new(reply));
        id
    });
    let mut msg = json!({ "id": id, "method": method, "params": params });
    if let Some(session) = session {
        msg["sessionId"] = json!(session);
    }
    let sent = browser
        .host()
        .map(|host| host.send_dev_tools_message(Some(msg.to_string().as_bytes())))
        .unwrap_or(0);
    if sent == 0 {
        eprintln!("cdp: could not send {method}");
    }
}

/// Send several methods in order and call `done` after the last reply. Prints any error.
pub fn send_all(
    browser: &Browser,
    mut calls: Vec<(&'static str, Value)>,
    done: impl FnOnce() + 'static,
) {
    if calls.is_empty() {
        return done();
    }
    let (method, params) = calls.remove(0);
    let next = browser.clone();
    send(browser, None, method, params, move |msg| {
        match msg.get("error") {
            Some(error) => println!("cdp {method}: ERROR {error}"),
            None => println!("cdp {method}: ok"),
        }
        send_all(&next, calls, done);
    });
}

/// Evaluate `expression` in the main frame and hand its (JSON-serialisable) value to `reply`.
pub fn eval(browser: &Browser, expression: &str, reply: impl FnOnce(Value) + 'static) {
    let params = json!({ "expression": expression, "awaitPromise": true, "returnByValue": true });
    send(browser, None, "Runtime.evaluate", params, move |msg| {
        reply(msg["result"]["result"]["value"].clone());
    });
}

/// Save a PNG of the page (as composited, so GPU canvases are included) to `path`.
pub fn screenshot(browser: &Browser, path: std::path::PathBuf, done: impl FnOnce() + 'static) {
    send(
        browser,
        None,
        "Page.captureScreenshot",
        json!({ "format": "png" }),
        move |msg| {
            let png = msg["result"]["data"]
                .as_str()
                .and_then(|data| base64_decode(Some(&cs(data))))
                .map(|binary| {
                    let mut bytes = vec![0u8; binary.size()];
                    binary.data(Some(&mut bytes), 0);
                    bytes
                });
            match png {
                Some(bytes) => {
                    let _ = std::fs::create_dir_all(path.parent().unwrap());
                    let saved = std::fs::write(&path, &bytes).is_ok();
                    println!(
                        "screenshot {} bytes saved={saved} {}",
                        bytes.len(),
                        path.display()
                    );
                }
                None => println!(
                    "screenshot failed: {}",
                    msg.get("error").unwrap_or(&Value::Null)
                ),
            }
            done();
        },
    );
}

/// `execute_dev_tools_method`, the DictionaryValue flavour, kept to show it works too.
pub fn execute_method(browser: &Browser, method: &str, params: &Value) -> i32 {
    let parsed = parse_json(Some(&cs(&params.to_string())), JsonParserOptions::default());
    let mut dict = parsed.and_then(|value| value.dictionary());
    browser
        .host()
        .map(|host| host.execute_dev_tools_method(0, Some(&cs(method)), dict.as_mut()))
        .unwrap_or(0)
}

#[allow(dead_code)]
pub fn url_of(browser: &Browser) -> String {
    browser
        .main_frame()
        .map(|f| us(&f.url()))
        .unwrap_or_default()
}
