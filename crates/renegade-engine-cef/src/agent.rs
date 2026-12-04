//! The page agent (pipeline station 6, ARCHITECTURE §8): a script the app gives at start, run in
//! every `http` and `https` frame of a tab before the page's own scripts, and the messages
//! between it and the app.
//!
//! Spike S4: the renderer hook runs a script at the moment a frame's V8 context exists, before
//! the document is parsed, in every kind of frame (a cross-site one too, in its own process);
//! the script travels in the browser's `extra_info`. The agent is an expression: a function this
//! calls with `send`, a native function that sends a process message to the browser process,
//! with the tab's data, and with `load`, a native function that runs one of the app's libraries
//! in the frame and returns its value; it returns the function the app's answers are passed to.
//! The browser process side is [`message_received`].
//!
//! A library (Cookie Monster's autoconsent: some 700 KB) is run only where the agent asks for
//! it, by the engine, so a page's content security policy, which may forbid `eval`, does not
//! apply. It travels in `extra_info` too, and each renderer process keeps one copy.
//!
//! A round trip to the app is slow while a page loads: 40 to 430 ms from the agent to the
//! browser process's UI thread, 10 to 100 ms back, measured on a news site, often after the
//! page's first paint. What must apply before that comes in the data.
//!
//! What must run before the page's first script (Shield's scriptlets) is worked out here, in
//! the renderer process, by the app's page script ([`PageScript`], given to
//! [`crate::run_subprocess`]) from the tab's rules and the page state: its code runs first, and
//! what it says it ran goes to the agent. The page state ([`Engine::set_page_state`]) is
//! numbered; each renderer process keeps the newest it heard, from a tab's `extra_info` or from
//! a message to every frame (`renegade.state`).
//!
//! Identity layer 2 (D41, D46) comes the same way: the tab carries its persona's identity, and
//! the page script returns the identity script with the values of the tab's top-level site. It
//! runs in every frame of a web page, `about:blank`, `srcdoc`, `blob:` and `data:` ones too (a
//! fresh frame's own prototypes must not give the real machine away); the agent, only in
//! `http` and `https` frames. The top-level page is the main frame's address where this process
//! has the main frame, and otherwise, in a cross-site frame's own process, the last of
//! `location.ancestorOrigins`, read before the page's scripts (S4, "Found in M3"): so a site's
//! pause reaches the scriptlets of its cross-site frames too.
//!
//! [`Engine::set_page_state`]: renegade_engine::Engine::set_page_state

use super::{DELEGATE, cs};
use cef::*;
use log::warn;
use renegade_engine::ViewId;
use std::{cell::RefCell, collections::HashMap, sync::OnceLock};

/// The app's page script: from a tab's rules, the page state, what the tab carries for its
/// persona's identity, the page's address (the top-level page's origin in a cross-site frame's
/// own process) and the frame's, the code to run in the frame before anything else and a note
/// for the agent (its fourth argument), or nothing. Runs in the renderer process, on its main
/// thread, in every frame of a tab; the agent runs only in `http` and `https` frames.
pub type PageScript = fn(
    rules: &str,
    state: &str,
    identity: &str,
    page: &str,
    frame: &str,
) -> Option<(String, String)>;

pub(crate) static PAGE_SCRIPT: OnceLock<PageScript> = OnceLock::new();

/// The keys of the agent's script, data and libraries, and of the page script's rules and
/// state, in `extra_info`.
const SCRIPT_KEY: &str = "agent";
const DATA_KEY: &str = "agent_data";
const LIBRARIES_KEY: &str = "agent_libraries";
const RULES_KEY: &str = "page_rules";
const STATE_KEY: &str = "page_state";
const STATE_NUMBER_KEY: &str = "page_state_number";
const IDENTITY_KEY: &str = "identity";
/// The name of the process messages between the agent and the app, both ways.
const MESSAGE: &str = "renegade.agent";
/// The name of the message that carries the page state to every frame.
const STATE_MESSAGE: &str = "renegade.state";
/// The longest message the browser process takes from an agent: a renderer may be compromised.
const MESSAGE_MAX: usize = 1 << 20;

/// The `extra_info` for a tab's browser: the agent's script, the tab's data for it, and the
/// libraries it may load, by name.
pub(crate) fn extra_info(
    script: &str,
    data: &str,
    libraries: &[(String, String)],
    rules: &str,
    identity: &str,
    state: &(i32, String),
) -> Option<DictionaryValue> {
    let info = dictionary_value_create()?;
    info.set_string(Some(&cs(IDENTITY_KEY)), Some(&cs(identity)));
    info.set_string(Some(&cs(SCRIPT_KEY)), Some(&cs(script)));
    info.set_string(Some(&cs(DATA_KEY)), Some(&cs(data)));
    info.set_string(Some(&cs(RULES_KEY)), Some(&cs(rules)));
    info.set_string(Some(&cs(STATE_KEY)), Some(&cs(&state.1)));
    info.set_int(Some(&cs(STATE_NUMBER_KEY)), state.0);
    let mut all = dictionary_value_create()?;
    for (name, code) in libraries {
        all.set_string(Some(&cs(name)), Some(&cs(code)));
    }
    info.set_dictionary(Some(&cs(LIBRARIES_KEY)), Some(&mut all));
    Some(info)
}

fn text(s: &CefStringUserfree) -> String {
    CefString::from(s).to_string()
}

/// The string in a message's first argument.
fn argument(message: &ProcessMessage) -> Option<String> {
    let arguments = message.argument_list()?;
    Some(text(&arguments.string(0)))
}

fn new_message(body: &str) -> Option<ProcessMessage> {
    let message = process_message_create(Some(&cs(MESSAGE)))?;
    message.argument_list()?.set_string(0, Some(&cs(body)));
    Some(message)
}

fn is_http(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

// ---------------------------------------------------------------------------------------------
// Browser process.

/// Sends the numbered page state to every frame of `browser`: each renderer process that hosts
/// one keeps it.
pub(crate) fn send_state(browser: &Browser, state: &(i32, String)) {
    let mut ids = CefStringList::new();
    browser.frame_identifiers(Some(&mut ids));
    for id in ids.into_iter() {
        if let Some(frame) = browser.frame_by_identifier(Some(&cs(&id.to_string()))) {
            send_state_to(&frame, state);
        }
    }
}

/// Sends the numbered page state to the renderer process of `frame`. Also as each document
/// starts: a process started for a tab knows only the state from when the tab was created, so
/// its next document is right, a reload at the latest.
pub(crate) fn send_state_to(frame: &Frame, state: &(i32, String)) {
    let Some(mut message) = process_message_create(Some(&cs(STATE_MESSAGE))) else {
        return;
    };
    if let Some(arguments) = message.argument_list() {
        arguments.set_int(0, state.0);
        arguments.set_string(1, Some(&cs(&state.1)));
    }
    frame.send_process_message(ProcessId::RENDERER, Some(&mut message));
}

/// Sends `body` to the agent of `frame` (`Engine::tell_agent`): its renderer passes it to the
/// agent's answer function, as it does an answer.
pub(crate) fn tell(frame: &Frame, body: &str) {
    if let Some(mut message) = new_message(body) {
        frame.send_process_message(ProcessId::RENDERER, Some(&mut message));
    }
}

/// A message from the agent in `frame` of tab `view`: the app answers it, on the UI thread.
pub(crate) fn message_received(
    view: ViewId,
    browser: Option<&mut Browser>,
    frame: Option<&mut Frame>,
    message: Option<&mut ProcessMessage>,
) -> bool {
    let (Some(frame), Some(message)) = (frame, message) else {
        return false;
    };
    if text(&message.name()) != MESSAGE {
        return false;
    }
    let (Some(body), Some(delegate)) = (argument(message), DELEGATE.get()) else {
        return true;
    };
    if body.len() > MESSAGE_MAX {
        warn!(
            "an agent's message was too long ({} bytes); ignored",
            body.len()
        );
        return true;
    }
    let about = renegade_engine::Frame {
        id: text(&frame.identifier()),
        url: text(&frame.url()),
        main: frame.is_main() != 0,
        page: browser
            .and_then(|b| b.main_frame())
            .map(|f| text(&f.url()))
            .unwrap_or_default(),
    };
    if let Some(answer) = delegate
        .on_agent_message(view, &about, &body)
        .and_then(|answer| new_message(&answer))
    {
        let mut answer = answer;
        frame.send_process_message(ProcessId::RENDERER, Some(&mut answer));
    }
    true
}

// ---------------------------------------------------------------------------------------------
// Renderer process: its main thread runs all of this.

/// What the agent and the page script get in a tab's frames.
#[derive(Clone)]
struct ForTab {
    script: String,
    data: String,
    rules: String,
    identity: String,
}

thread_local! {
    /// The agent's script and data, and the page script's rules, for each browser this process
    /// hosts a frame of, by browser id.
    static SCRIPTS: RefCell<HashMap<i32, ForTab>> = RefCell::default();
    /// The newest page state this process heard, with its number.
    static STATE: RefCell<(i32, String)> = RefCell::default();
    /// Each frame's agent: its context and the function its answers go to, by frame id.
    static AGENTS: RefCell<HashMap<String, (V8Context, V8Value)>> = RefCell::default();
    /// The libraries the agent may load, by name: the same for every tab of a run, kept once.
    static LIBRARIES: RefCell<HashMap<String, String>> = RefCell::default();
}

pub(crate) fn render_process_handler() -> RenderProcessHandler {
    Renderer::new()
}

wrap_render_process_handler! {
    struct Renderer;

    impl RenderProcessHandler {
        fn on_browser_created(&self, browser: Option<&mut Browser>, extra_info: Option<&mut DictionaryValue>) {
            let (Some(browser), Some(info)) = (browser, extra_info) else {
                return;
            };
            if info.has_key(Some(&cs(SCRIPT_KEY))) != 0 {
                let script = text(&info.string(Some(&cs(SCRIPT_KEY))));
                let data = text(&info.string(Some(&cs(DATA_KEY))));
                let rules = text(&info.string(Some(&cs(RULES_KEY))));
                let identity = text(&info.string(Some(&cs(IDENTITY_KEY))));
                SCRIPTS.with_borrow_mut(|scripts| scripts.insert(browser.identifier(), ForTab { script, data, rules, identity }));
                let state = (info.int(Some(&cs(STATE_NUMBER_KEY))), text(&info.string(Some(&cs(STATE_KEY)))));
                keep_state(state);
            }
            let libraries = info.dictionary(Some(&cs(LIBRARIES_KEY)));
            if let Some(libraries) = libraries.filter(|_| LIBRARIES.with_borrow(HashMap::is_empty)) {
                let mut names = CefStringList::new();
                libraries.keys(Some(&mut names));
                LIBRARIES.with_borrow_mut(|kept| {
                    for name in names.into_iter().map(|n| n.to_string()) {
                        let code = text(&libraries.string(Some(&cs(&name))));
                        kept.insert(name, code);
                    }
                });
            }
        }

        fn on_browser_destroyed(&self, browser: Option<&mut Browser>) {
            if let Some(browser) = browser {
                SCRIPTS.with_borrow_mut(|scripts| scripts.remove(&browser.identifier()));
            }
        }

        fn on_context_created(&self, browser: Option<&mut Browser>, frame: Option<&mut Frame>, context: Option<&mut V8Context>) {
            let (Some(browser), Some(frame), Some(context)) = (browser, frame, context) else {
                return;
            };
            let Some(tab) = SCRIPTS.with_borrow(|scripts| scripts.get(&browser.identifier()).cloned()) else {
                return;
            };
            let url = text(&frame.url());
            let page = browser
                .main_frame()
                .map(|main| text(&main.url()))
                .filter(|page| !page.is_empty())
                .unwrap_or_else(|| top_origin(context));
            if !is_http(&page) {
                return;
            }
            // The page script first: nothing of the page's may run before it.
            let ran = PAGE_SCRIPT.get().and_then(|page_script| {
                let state = STATE.with_borrow(|state| state.1.clone());
                page_script(&tab.rules, &state, &tab.identity, &page, &url)
            });
            let ran = ran.map(|(code, ran)| {
                let (mut value, mut thrown) = (None, None);
                context.eval(Some(&cs(&code)), Some(&cs("renegade://agent/page.js")), 1, Some(&mut value), Some(&mut thrown));
                if let Some(thrown) = thrown {
                    warn!("the page script threw: {}", text(&thrown.message()));
                }
                ran
            });
            if !is_http(&url) {
                return;
            }
            let (mut agent, mut exception) = (None, None);
            context.eval(Some(&cs(&tab.script)), Some(&cs("renegade://agent/agent.js")), 1, Some(&mut agent), Some(&mut exception));
            let send = v8_value_create_function(Some(&cs("send")), Some(&mut AgentSend::new()));
            let data = v8_value_create_string(Some(&cs(&tab.data)));
            let load = v8_value_create_function(Some(&cs("load")), Some(&mut AgentLoad::new()));
            let ran = v8_value_create_string(Some(&cs(&ran.unwrap_or_default())));
            let receive = agent.filter(|a| a.is_function() != 0).and_then(|agent| {
                agent.execute_function_with_context(Some(&mut context.clone()), None, Some(&[send, data, load, ran]))
            });
            match receive.filter(|r| r.is_function() != 0) {
                Some(receive) => {
                    let id = text(&frame.identifier());
                    AGENTS.with_borrow_mut(|agents| agents.insert(id, (context.clone(), receive)));
                }
                None => warn!(
                    "the page agent did not start: {}",
                    exception.map(|e| text(&e.message())).unwrap_or_default()
                ),
            }
        }

        fn on_context_released(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>, context: Option<&mut V8Context>) {
            let (Some(frame), Some(context)) = (frame, context) else {
                return;
            };
            let id = text(&frame.identifier());
            AGENTS.with_borrow_mut(|agents| {
                if agents.get(&id).is_some_and(|(known, _)| known.is_same(Some(&mut context.clone())) != 0) {
                    agents.remove(&id);
                }
            });
        }

        fn on_process_message_received(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>, _source_process: ProcessId, message: Option<&mut ProcessMessage>) -> ::std::os::raw::c_int {
            let (Some(frame), Some(message)) = (frame, message) else {
                return 0;
            };
            if text(&message.name()) == STATE_MESSAGE {
                if let Some(arguments) = message.argument_list() {
                    keep_state((arguments.int(0), text(&arguments.string(1))));
                }
                return 1;
            }
            if text(&message.name()) != MESSAGE {
                return 0;
            }
            let Some(body) = argument(message) else {
                return 1;
            };
            let agent = AGENTS.with_borrow(|agents| agents.get(&text(&frame.identifier())).cloned());
            if let Some((mut context, receive)) = agent {
                let body = v8_value_create_string(Some(&cs(&body)));
                receive.execute_function_with_context(Some(&mut context), None, Some(&[body]));
            }
            1
        }
    }
}

/// The top-level page's origin, from a frame's `location.ancestorOrigins` (the last is the top
/// page's); empty in a top-level frame, or where it cannot be read. Read before any script of
/// the page's has run, so nothing of the page's can answer instead.
fn top_origin(context: &V8Context) -> String {
    let code = "(() => { const a = location.ancestorOrigins; return a && a.length ? a[a.length - 1] : ''; })()";
    let (mut value, mut thrown) = (None, None);
    context.eval(
        Some(&cs(code)),
        Some(&cs("renegade://agent/top.js")),
        1,
        Some(&mut value),
        Some(&mut thrown),
    );
    value
        .filter(|v| v.is_string() != 0)
        .map(|v| text(&v.string_value()))
        .unwrap_or_default()
}

/// Keeps `state` if it is newer than the one this process has.
fn keep_state(state: (i32, String)) {
    STATE.with_borrow_mut(|kept| {
        if state.0 > kept.0 {
            *kept = state;
        }
    });
}

// The agent's `load(name)`: runs a library in the frame's context and returns its value (an
// exception if there is no such library, or it threw).
wrap_v8_handler! {
    struct AgentLoad;

    impl V8Handler {
        fn execute(
            &self,
            _name: Option<&CefString>,
            _object: Option<&mut V8Value>,
            arguments: Option<&[Option<V8Value>]>,
            retval: Option<&mut Option<V8Value>>,
            exception: Option<&mut CefString>,
        ) -> ::std::os::raw::c_int {
            let name = arguments
                .and_then(|a| a.first().cloned().flatten())
                .filter(|a| a.is_string() != 0)
                .map(|a| text(&a.string_value()));
            let code = name.and_then(|name| LIBRARIES.with_borrow(|kept| kept.get(&name).cloned()));
            let context = v8_context_get_current_context();
            let (Some(code), Some(context)) = (code, context) else {
                if let Some(exception) = exception {
                    *exception = cs("no such library");
                }
                return 1;
            };
            let (mut value, mut thrown) = (None, None);
            context.eval(Some(&cs(&code)), Some(&cs("renegade://agent/library.js")), 1, Some(&mut value), Some(&mut thrown));
            match (value, thrown) {
                (Some(value), None) => {
                    if let Some(retval) = retval {
                        *retval = Some(value);
                    }
                }
                (_, thrown) => {
                    if let Some(exception) = exception {
                        *exception = cs(&thrown.map(|t| text(&t.message())).unwrap_or_default());
                    }
                }
            }
            1
        }
    }
}

// The agent's `send(message)`: passes a string to the app, through the browser process.
wrap_v8_handler! {
    struct AgentSend;

    impl V8Handler {
        fn execute(
            &self,
            _name: Option<&CefString>,
            _object: Option<&mut V8Value>,
            arguments: Option<&[Option<V8Value>]>,
            _retval: Option<&mut Option<V8Value>>,
            _exception: Option<&mut CefString>,
        ) -> ::std::os::raw::c_int {
            let body = arguments
                .and_then(|a| a.first().cloned().flatten())
                .filter(|a| a.is_string() != 0)
                .map(|a| text(&a.string_value()));
            let frame = v8_context_get_current_context().and_then(|c| c.frame());
            if let (Some(frame), Some(mut message)) = (frame, body.and_then(|b| new_message(&b))) {
                frame.send_process_message(ProcessId::BROWSER, Some(&mut message));
            }
            1
        }
    }
}
