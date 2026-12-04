//! [`renegade_engine::Engine`] implemented with Chromium through CEF. With `renegade-app`, the
//! only crate that may touch CEF or contain FFI `unsafe` (AGENTS.md rule 3).
//!
//! Window arrangement (D16, spike S6): each window and its shell are CEF Views. A shell is an
//! Alloy style browser view filling its window, on the global request context. Every tab is a
//! Chrome style browser in a native child window of one window, on its persona's request
//! context, placed by turning the app's DIP rectangle into that window's client pixels. A tab
//! moves to another window by reparenting its native window (D140, S9).
//!
//! Threads: everything here runs on the CEF UI thread, the thread that calls [`run`]. Events
//! for the app are posted to that thread, never delivered from inside an [`Engine`] method.

#[cfg(not(windows))]
compile_error!("renegade-engine-cef supports Windows only until M11.");

mod agent;
mod devtools;
mod identity;
pub use agent::PageScript;
pub use identity::OverridesFn;

/// Gives the engine the app's overrides function (identity layer 1). Call before [`run`].
pub fn set_overrides(f: OverridesFn) {
    let _ = identity::OVERRIDES.set(f);
}
mod downloads;
mod gesture;
mod network;
mod permissions;
mod popup;
mod privacy;
mod quiet;
mod scheme;
mod win;

use cef::{sys::cef_window_handle_t, *};
use log::{debug, error, info, warn};
use renegade_engine::{
    DownloadAction, Engine, EngineDelegate, EngineEvent, Key, Nav, PageCommand, Rect as DipRect,
    Screen, ViewId, ViewOptions, WindowBounds, WindowButton, place_window, zoom_percent,
};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    ffi::{CStr, c_char, c_void},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cannot create the engine directory {path}: {source}")]
    Directory {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("the engine did not start (is Renegade already running with this profile?)")]
    Start,
    /// Renegade runs with this profile already, and Chromium handed it this start's arguments.
    #[error("Renegade is running already; the addresses went to it")]
    HandedOver,
}

/// Entry point for every process: Chromium starts this same program again for its renderer,
/// GPU and utility processes. In one of those it runs the process and returns its exit code.
/// In the browser process it returns `None` at once; then call [`run`].
///
/// `sandbox_info` is what CEF's bootstrap executable hands the sandboxed DLL (D21), or null in
/// the plain executable, which runs without the sandbox.
pub fn run_subprocess(sandbox_info: *mut c_void, page_script: PageScript) -> Option<i32> {
    let _ = agent::PAGE_SCRIPT.set(page_script);
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
    let args = args::Args::new();
    let mut app = RenegadeApp::new();
    let code = execute_process(
        Some(args.as_main_args()),
        Some(&mut app),
        sandbox_info.cast(),
    );
    (code >= 0).then_some(code)
}

/// The extension folders the engine loads (D15), set once before [`run`]. A folder whose path
/// has a comma cannot be named on Chromium's command line and is left out.
pub fn set_extensions(folders: &[PathBuf]) {
    let named = folders.iter().map(|f| f.to_string_lossy().into_owned());
    let (named, comma): (Vec<_>, Vec<_>) = named.partition(|f| !f.contains(','));
    for folder in comma {
        warn!("an extension folder's path has a comma, so it cannot load: {folder}");
    }
    let _ = EXTENSIONS.set(named);
}

static EXTENSIONS: OnceLock<Vec<String>> = OnceLock::new();

/// The engine's Chromium version, as Chrome gives it (`156.0.8078.100`): what the Chrome Web
/// Store is told, so it sends packages this engine can run.
pub fn chrome_version() -> String {
    use cef::sys::{
        CHROME_VERSION_BUILD, CHROME_VERSION_MAJOR, CHROME_VERSION_MINOR, CHROME_VERSION_PATCH,
    };
    format!(
        "{CHROME_VERSION_MAJOR}.{CHROME_VERSION_MINOR}.{CHROME_VERSION_BUILD}.{CHROME_VERSION_PATCH}"
    )
}

/// Starts the engine with its data in `<profile_dir>/engine/` (`profile_dir` must be absolute)
/// and runs it until the window has closed and every browser is gone. `delegate` hears
/// [`EngineEvent::Ready`] first; it drives the engine through [`CefEngine`] and answers
/// `renegade://` requests: every host from the shell, only `public_hosts` from tabs.
/// `engine_log`: where Chromium writes its own log, page console output included; `None` (the
/// default) writes none. `agent`: the page agent, run in every `http` and `https` frame of a tab
/// before the page's scripts ([`EngineDelegate::on_agent_message`]).
pub fn run(
    profile_dir: &Path,
    public_hosts: &'static [&'static str],
    agent: &'static str,
    agent_libraries: Vec<(String, String)>,
    delegate: Arc<dyn EngineDelegate>,
    engine_log: Option<&Path>,
    sandbox_info: *mut c_void,
) -> Result<(), Error> {
    let engine_dir = profile_dir.join("engine");
    std::fs::create_dir_all(&engine_dir).map_err(|source| Error::Directory {
        path: engine_dir.clone(),
        source,
    })?;
    let _ = DELEGATE.set(delegate);
    let _ = PUBLIC_HOSTS.set(public_hosts);
    let _ = AGENT.set(agent);
    let _ = AGENT_LIBRARIES.set(agent_libraries);
    ENGINE_LOG_ON.store(engine_log.is_some(), Ordering::Relaxed);
    with(|s| s.engine_dir = engine_dir.clone());
    let settings = Settings {
        // The plain executable (`cargo run`) runs without the sandbox; the DLL that CEF's
        // bootstrap loads runs with it (D21).
        no_sandbox: sandbox_info.is_null() as i32,
        root_cache_path: cs(&engine_dir.to_string_lossy()),
        // Without this Chromium writes `chrome_debug.log` beside the profile and `debug.log`
        // beside the program, page console output and its URLs included. Off, the file is the
        // null device: Chromium hands its handle to every process, and some still write a
        // warning through it whatever the severity says.
        log_severity: match engine_log {
            Some(_) => LogSeverity::INFO,
            None => LogSeverity::DISABLE,
        },
        log_file: cs(
            &engine_log.map_or_else(|| "NUL".to_owned(), |p| p.to_string_lossy().into_owned())
        ),
        ..Default::default()
    };
    let args = args::Args::new();
    let mut app = RenegadeApp::new();
    let started = initialize(
        Some(args.as_main_args()),
        Some(&settings),
        Some(&mut app),
        sandbox_info.cast(),
    );
    if started != 1 {
        let notified = sys::cef_resultcode_t::CEF_RESULT_CODE_NORMAL_EXIT_PROCESS_NOTIFIED as i32;
        return Err(match get_exit_code() == notified {
            true => Error::HandedOver,
            false => Error::Start,
        });
    }
    run_message_loop();
    shutdown();
    Ok(())
}

/// The engine, as the app drives it. A handle to state that lives on the UI thread: call its
/// methods there.
#[derive(Clone, Copy, Debug, Default)]
pub struct CefEngine;

impl Engine for CefEngine {
    fn open_window(&self, shell_url: &str, bounds: Option<WindowBounds>) -> ViewId {
        let view = next_id();
        let shell = browser_view_create(
            Some(&mut ViewClient::new(view)),
            Some(&cs(shell_url)),
            Some(&BrowserSettings::default()),
            None,
            None,
            Some(&mut ShellView::new()),
        );
        let Some(shell) = shell else {
            error!("could not create the shell view");
            return view;
        };
        with(|s| {
            s.windows.push(Win {
                shell: view,
                view: shell.clone(),
                window: None,
                last_focus: None,
                wanted_focus: None,
                focus_on_return: None,
                hidden: false,
                popups: Vec::new(),
                closing: false,
            })
        });
        let bounds = bounds.map(|b| place_window(b, &screens()));
        window_create_top_level(Some(&mut ShellWindow::new(view, shell, bounds)));
        view
    }

    fn create_view(&self, opts: ViewOptions) -> ViewId {
        let view = next_id();
        with(|s| {
            let window = s.window_for(opts.window);
            s.tabs.push(Tab {
                view,
                window,
                waiting: None,
                browser: None,
                bounds: opts.bounds,
                visible: opts.visible,
                focus_pending: false,
                created: false,
                closing: false,
                with_window: false,
                placed: None,
                zoom: 100,
                jar: opts.persona.clone(),
                burner: opts.burner,
                identity: opts.identity.clone(),
                first: Some(opts.url.clone()),
                extra: None,
                seen_by_chromium: false,
                hidden_by_devtools: false,
            });
        });
        let libraries = AGENT_LIBRARIES.get().map_or(&[][..], Vec::as_slice);
        let state = lock(&PAGE_STATE).clone();
        let agent = AGENT.get().and_then(|script| {
            agent::extra_info(
                script,
                &opts.agent_data,
                libraries,
                &opts.page_rules,
                &opts.identity,
                &state,
            )
        });
        let extra = agent.as_ref().and_then(|a| a.copy(0));
        with(|s| s.tab_mut(view).map(|t| t.extra = extra));
        if !jar_name(&opts.persona) {
            error!("tab {view:?} asked for a jar no persona can have");
            with(|s| s.tabs.retain(|t| t.view != view));
            return view;
        }
        // The persona's request context, if it is ready; otherwise the tab waits for it (S3,
        // rule 2), and the first tab of a persona has it made.
        let waiting = (view, agent);
        let next = with(|s| match s.jars.get_mut(&opts.persona) {
            Some(Jar::Ready(context)) => Ok((context.clone(), waiting)),
            Some(Jar::Starting(tabs)) => {
                tabs.push(waiting);
                Err(false)
            }
            None => {
                s.jars
                    .insert(opts.persona.clone(), Jar::Starting(vec![waiting]));
                Err(true)
            }
        });
        match next {
            Some(Ok((context, (view, agent)))) => create_browser(view, agent, context),
            Some(Err(true)) => open_jar(&opts.persona, opts.burner),
            _ => {}
        }
        view
    }

    fn close_view(&self, view: ViewId) {
        let host = with(|s| {
            let tab = s.tab_mut(view)?;
            tab.closing = true;
            tab.browser.as_ref()?.host()
        })
        .flatten();
        // Without a browser yet, `on_tab_created` closes it once it exists. With one, every
        // request goes to Chrome: a page whose "Leave site?" was answered with Cancel stays
        // open, and nothing tells us, so the next request must try again (a request while the
        // page is still asking changes nothing).
        if let Some(host) = host {
            host.close_browser(0);
        }
    }

    // S9: `SetParent`, then placed again at the new window's scale, raised above its shell and
    // told it was resized; the page goes on as it was.
    fn move_view(&self, view: ViewId, window: ViewId) {
        let emptied = with(|s| {
            s.win(window)?;
            let tab = s.tab_mut(view)?;
            let from = std::mem::replace(&mut tab.window, window);
            let emptied = from != window && s.tabs.iter().all(|t| t.window != from);
            s.win(from)
                .and_then(|w| w.window.clone())
                .filter(|_| emptied)
        });
        let Some(emptied) = emptied else {
            warn!("could not move {view:?} into {window:?}");
            return;
        };
        reparent(view);
        if let Some(from) = emptied {
            post(move || from.close());
        }
    }

    fn activate_window(&self, window: ViewId) {
        if let Some(window) = with(|s| s.win(window)?.window.clone()).flatten() {
            window.activate();
        }
    }

    // D143: Win32's window under the point (Views knows bounds, not which window is on top).
    fn window_at(&self, x: i32, y: i32) -> Option<ViewId> {
        let pixels = display_convert_screen_point_to_pixels(Some(&Point { x, y }));
        let root = win::top_level_at(pixels.x, pixels.y);
        with(|s| {
            let ours =
                |w: &&Win| (w.window.as_ref()).is_some_and(|v| v.window_handle().0 == root.0);
            s.windows.iter().find(ours).map(|w| w.shell)
        })
        .flatten()
    }

    fn set_bounds(&self, view: ViewId, rect: DipRect) {
        with(|s| match s.popup_mut(view) {
            Some(popup) => popup.bounds = rect,
            None => _ = s.tab_mut(view).map(|t| t.bounds = rect),
        });
        place(view);
    }

    fn set_visible(&self, view: ViewId, visible: bool) {
        // A panel ([`Engine::create_panel`]) takes the keyboard as it shows, and gives it back
        // to its window as it hides.
        let panel = with(|s| match s.popup_mut(view) {
            Some(popup) => {
                let changed = popup.visible != visible;
                popup.visible = visible;
                (popup.keyboard && changed).then(|| popup.browser.as_ref()?.host())?
            }
            None => s.tab_mut(view).and_then(|t| {
                t.visible = visible;
                None
            }),
        })
        .flatten();
        place(view);
        let Some(host) = panel else { return };
        if visible {
            win::activate(host.window_handle());
            host.set_focus(1);
        } else if let Some(window) =
            with(|s| s.window_of(view).and_then(|w| s.win(w)?.window.clone())).flatten()
        {
            window.activate();
        }
    }

    fn set_window_shown(&self, window: ViewId, shown: bool) {
        with(|s| s.win(window).map(|w| w.hidden = !shown));
        place_all();
    }

    fn focus(&self, view: ViewId) {
        enum Target {
            Shell(ViewId, BrowserView),
            Tab(Option<BrowserHost>),
        }
        let target = with(|s| {
            let window = s.window_of(view)?;
            let win = s.win(window)?;
            win.wanted_focus = Some(view);
            // Not in a window in the background: it takes the keyboard once its window is
            // active again (`on_window_activation_changed`), without taking the front.
            if win.window.as_ref().is_none_or(|w| w.is_active() == 0) {
                win.focus_on_return = Some(view);
                return None;
            }
            match win.shell == view {
                true => {
                    let shell = win.view.clone();
                    // A tab still being created must not take the focus back once it exists.
                    (s.tabs.iter_mut())
                        .filter(|t| t.window == window)
                        .for_each(|t| t.focus_pending = false);
                    Some(Target::Shell(window, shell))
                }
                false => {
                    let tab = s.tab_mut(view)?;
                    let host = tab.browser.as_ref().and_then(|b| b.host());
                    tab.focus_pending = host.is_none();
                    Some(Target::Tab(host))
                }
            }
        })
        .flatten();
        match target {
            Some(Target::Shell(window, shell)) => {
                shell.request_focus();
                take_focus_from_tabs(window);
                shell_focused(window);
            }
            Some(Target::Tab(Some(host))) => host.set_focus(1),
            _ => {}
        }
        debug!(
            "focus({view:?}) asked; win32 focus now in {}",
            focus_owner()
        );
    }

    fn navigate(&self, view: ViewId, url: &str) {
        if let Some(frame) = tab_browser(view).and_then(|b| b.main_frame()) {
            frame.load_url(Some(&cs(url)));
        }
    }

    fn nav(&self, view: ViewId, nav: Nav) {
        let Some(browser) = tab_browser(view) else {
            return;
        };
        match nav {
            Nav::Back => browser.go_back(),
            Nav::Forward => browser.go_forward(),
            Nav::Reload => browser.reload(),
            Nav::ReloadFresh => browser.reload_ignore_cache(),
            Nav::Stop => browser.stop_load(),
        }
    }

    fn run_script(&self, view: ViewId, js: &str) {
        let browser = with(|s| {
            if let Some(win) = s.windows.iter().find(|w| w.shell == view) {
                return win.view.browser();
            }
            match s.popup_mut(view) {
                Some(popup) => popup.browser.clone(),
                None => s.tab_mut(view)?.browser.clone(),
            }
        })
        .flatten();
        if let Some(frame) = browser.and_then(|b| b.main_frame()) {
            frame.execute_java_script(Some(&cs(js)), None, 0);
        }
    }

    fn tell_agent(&self, view: ViewId, message: &str) {
        if let Some(frame) = tab_browser(view).and_then(|b| b.main_frame()) {
            agent::tell(&frame, message);
        }
    }

    fn page_command(&self, view: ViewId, command: PageCommand) {
        let Some(host) = tab_browser(view).and_then(|b| b.host()) else {
            return;
        };
        match command {
            PageCommand::Find => host.execute_chrome_command(
                command_id(c"IDC_FIND"),
                WindowOpenDisposition::CURRENT_TAB,
            ),
            PageCommand::Print => host.print(),
            PageCommand::ZoomIn => host.zoom(ZoomCommand::IN),
            PageCommand::ZoomOut => host.zoom(ZoomCommand::OUT),
            PageCommand::ZoomReset => host.zoom(ZoomCommand::RESET),
            PageCommand::Mute => host.set_audio_muted(1),
            PageCommand::Unmute => host.set_audio_muted(0),
        }
        check_zoom();
    }

    fn set_fullscreen(&self, window: ViewId, fullscreen: bool) {
        if let Some(window) = with(|s| s.win(window)?.window.clone()).flatten() {
            window.set_fullscreen(fullscreen as i32);
        }
    }

    fn window_button(&self, window: ViewId, button: WindowButton) {
        let Some(window) = with(|s| s.win(window)?.window.clone()).flatten() else {
            return;
        };
        match button {
            WindowButton::Minimize => window.minimize(),
            WindowButton::Maximize if window.is_maximized() != 0 => window.restore(),
            WindowButton::Maximize => window.maximize(),
            // Posted: the click that asked is still being handled in the shell.
            WindowButton::Close => post(move || window.close()),
        }
    }

    fn close_window(&self) {
        let windows = with(|s| {
            s.quitting = true;
            s.windows
                .iter()
                .filter_map(|w| w.window.clone())
                .collect::<Vec<_>>()
        });
        for window in windows.unwrap_or_default() {
            post(move || window.close());
        }
    }

    fn exit_page_fullscreen(&self, view: ViewId) {
        if let Some(host) = tab_browser(view).and_then(|b| b.host()) {
            host.exit_fullscreen(1);
        }
    }

    fn download_action(&self, id: u32, action: DownloadAction) {
        downloads::act(id, action);
    }

    fn open_download(&self, path: &std::path::Path, reveal: bool) {
        downloads::open_path(path, reveal);
    }

    fn start_download(&self, view: ViewId, url: &str) {
        if let Some(host) = tab_browser(view).and_then(|b| b.host()) {
            host.start_download(Some(&CefString::from(url)));
        }
    }

    fn fetch(&self, url: &str) -> u64 {
        network::fetch(url)
    }

    fn fetch_to_file(&self, url: &str, path: &std::path::Path) -> u64 {
        network::fetch_to_file(url, path)
    }

    fn requester(&self) -> renegade_engine::Requester {
        std::sync::Arc::new(network::ask)
    }

    fn waker(&self) -> renegade_engine::Waker {
        // `emit` posts to the UI thread, from any thread.
        std::sync::Arc::new(|| emit(EngineEvent::Woken))
    }

    fn page_source(&self, view: ViewId) -> u64 {
        network::page_source(view)
    }

    fn devtools(&self, view: ViewId, method: &str, params: &str) -> u64 {
        let id = next_id().0;
        match tab_browser(view).and_then(|b| b.host()) {
            Some(host) => devtools::send(view, &host, id, method, params),
            None => emit(EngineEvent::DevTools {
                id,
                result: Err("no such tab".into()),
            }),
        }
        id
    }

    fn extension_worker(&self, view: ViewId, extension: &str, expression: &str) -> u64 {
        let id = next_id().0;
        match tab_browser(view).and_then(|b| b.host()) {
            Some(host) => devtools::extension_worker(view, &host, id, extension, expression),
            None => emit(EngineEvent::DevTools {
                id,
                result: Err("no such tab".into()),
            }),
        }
        id
    }

    fn set_gestures(&self, setup: renegade_engine::gesture::GestureSetup) {
        gesture::set(setup);
    }

    fn set_secure_dns(&self, on: bool) {
        if let Some(global) = preference_manager_get_global() {
            let mode = string_value(quiet::secure_dns_mode(on));
            set_preference(&global, "dns_over_https.mode", mode);
        }
    }

    fn create_popup(&self, window: ViewId, url: &str) -> ViewId {
        make_popup(window, url, false)
    }

    fn create_panel(&self, window: ViewId, url: &str) -> ViewId {
        make_popup(window, url, true)
    }

    fn open_extension_popup(&self, window: ViewId, persona: &str, url: &str, anchor: DipRect) {
        close_extension_popup();
        let Some(origin) = extension_origin(url) else {
            warn!("an extension popup must be an extension's page");
            return;
        };
        let parts = with(|s| match s.jars.get(persona) {
            Some(Jar::Ready(context)) => {
                let win = s.windows.iter().find(|w| w.shell == window)?;
                Some((win.window.clone()?, context.clone()))
            }
            _ => None,
        })
        .flatten();
        let Some((parent, mut context)) = parts else {
            warn!("no window or jar for an extension popup");
            return;
        };
        with(|s| s.extension_popup = Some((window, anchor, None)));
        // Like the list (`create_popup`), but it may be activated: popups have fields to type in.
        let info = WindowInfo {
            runtime_style: RuntimeStyle::ALLOY,
            style: win::POPUP_STYLE,
            ex_style: win::EXTENSION_POPUP_EX_STYLE,
            parent_window: parent.window_handle(),
            bounds: cef::Rect {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
            ..Default::default()
        };
        let mut client = ExtensionPopupClient::new(origin.to_owned(), persona.to_owned());
        let created = browser_host_create_browser(
            Some(&info),
            Some(&mut client),
            Some(&cs(url)),
            Some(&BrowserSettings::default()),
            None,
            Some(&mut context),
        );
        if created != 1 {
            error!("could not create an extension popup");
            with(|s| s.extension_popup = None);
        }
    }

    fn set_keep_running(&self, sites: &[String]) {
        let ready = with(|s| {
            s.keep_running = sites.to_vec();
            s.jars
                .values()
                .filter_map(|jar| match jar {
                    Jar::Ready(context) => Some(context.clone()),
                    Jar::Starting(_) => None,
                })
                .collect::<Vec<_>>()
        });
        for context in ready.unwrap_or_default() {
            keep_running(&context, sites);
        }
    }

    fn set_cookies(&self, persona: &str, cookies: Vec<renegade_engine::Cookie>) {
        if !jar_name(persona) {
            error!("cookies for a jar no persona can have");
            return;
        }
        let ready = with(|s| match s.jars.get(persona) {
            Some(Jar::Ready(context)) => Ok((context.clone(), cookies)),
            starting => {
                let open = starting.is_none();
                if open {
                    s.jars.insert(persona.to_owned(), Jar::Starting(Vec::new()));
                }
                let waiting = s.cookies_waiting.entry(persona.to_owned()).or_default();
                waiting.extend(cookies);
                Err(open)
            }
        });
        match ready {
            Some(Ok((context, cookies))) => put_cookies(&context, &cookies),
            Some(Err(true)) => open_jar(persona, false),
            _ => {}
        }
    }

    fn answer_permission(&self, id: u64, answer: renegade_engine::Answer) {
        permissions::answer(id, answer);
    }

    fn set_page_state(&self, state: &str) {
        let numbered = {
            let mut kept = lock(&PAGE_STATE);
            *kept = (kept.0 + 1, state.to_owned());
            kept.clone()
        };
        let browsers = with(|s| {
            s.tabs
                .iter()
                .filter_map(|t| t.browser.clone())
                .collect::<Vec<_>>()
        });
        for browser in browsers.unwrap_or_default() {
            agent::send_state(&browser, &numbered);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// State. Lives on the UI thread; `with` borrows it briefly.

static DELEGATE: OnceLock<Arc<dyn EngineDelegate>> = OnceLock::new();
static PUBLIC_HOSTS: OnceLock<&'static [&'static str]> = OnceLock::new();
static AGENT: OnceLock<&'static str> = OnceLock::new();
static AGENT_LIBRARIES: OnceLock<Vec<(String, String)>> = OnceLock::new();
/// The page state ([`Engine::set_page_state`]), numbered: a renderer keeps the newest it hears.
static PAGE_STATE: Mutex<(i32, String)> = Mutex::new((0, String::new()));
/// Chromium's own log is on (`RENEGADE_LOG` at debug): page console output may go into it.
static ENGINE_LOG_ON: AtomicBool = AtomicBool::new(false);
static LAST_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Default)]
struct State {
    engine_dir: PathBuf,
    /// The windows, in the order they were opened (D140).
    windows: Vec<Win>,
    tabs: Vec<Tab>,
    /// Each persona's request context, by persona: its jar (S3).
    jars: HashMap<String, Jar>,
    /// Cookies an import gives a jar that is still being made ([`Engine::set_cookies`]).
    cookies_waiting: HashMap<String, Vec<renegade_engine::Cookie>>,
    /// Browsers of any kind that exist, ours and Chrome's own.
    open_browsers: usize,
    /// Every window has closed.
    window_gone: bool,
    /// [`Engine::close_window`]: Renegade quits, every tab closes `with_window`.
    quitting: bool,
    downloads: HashMap<u32, downloads::Entry>,
    /// The tab whose next download asks where to save it ("Save link as…").
    save_as: Option<ViewId>,
    /// The app's own downloads ([`Engine::fetch`]) under way, kept until they end.
    fetches: HashMap<u64, Urlrequest>,
    /// An extension's popup ([`Engine::open_extension_popup`]): its window, its button, and its
    /// browser.
    extension_popup: Option<(ViewId, DipRect, Option<Browser>)>,

    /// The sites never frozen in the background ([`Engine::set_keep_running`]).
    keep_running: Vec<String>,
    /// Browsers Chrome made that were already handed to the app as tabs ([`adopt`]).
    adopted: HashSet<i32>,
    /// Pages' own popup windows (D162), with the window that owns each.
    web_popups: Vec<popup::WebPopup>,
}

/// A window: a Views top-level, its shell, and what is kept per window (D140).
struct Win {
    /// The shell's view, which names the window.
    shell: ViewId,
    view: BrowserView,
    /// Once Views has made it.
    window: Option<Window>,
    /// The shell or the showing tab that last had keyboard focus.
    last_focus: Option<ViewId>,
    /// The view the app last asked to focus.
    wanted_focus: Option<ViewId>,
    /// `last_focus` when the window was deactivated, or what the app asked to focus while it was
    /// not active.
    focus_on_return: Option<ViewId>,
    /// The window cannot be seen ([`Engine::set_window_shown`]): every tab in it is hidden.
    hidden: bool,
    /// The list and the panel over its tabs ([`Engine::create_popup`], [`Engine::create_panel`]).
    popups: Vec<Popup>,
    /// Its close has begun (`can_close`). ponytail: never cleared when a page cancels the close;
    /// the cost is that closing another window later counts as the last one and keeps its tabs.
    closing: bool,
}

struct Popup {
    view: ViewId,
    browser: Option<Browser>,
    bounds: DipRect,
    visible: bool,
    /// A panel: it takes the keyboard.
    keyboard: bool,
}

/// A persona's request context: being made, with the tabs that wait for it (their
/// `extra_info`), or ready.
enum Jar {
    Starting(Vec<(ViewId, Option<DictionaryValue>)>),
    Ready(RequestContext),
}

struct Tab {
    view: ViewId,
    /// Its window's shell.
    window: ViewId,
    /// Its window was not made yet when its jar was ready: what `create_browser` takes then.
    waiting: Option<(Option<DictionaryValue>, RequestContext)>,
    browser: Option<Browser>,
    bounds: DipRect,
    visible: bool,
    focus_pending: bool,
    /// `on_tab_created` has run: CEF has shown the window and handed it focus by itself.
    created: bool,
    closing: bool,
    /// It closes because the window does.
    with_window: bool,
    /// Where its window was last put, in client pixels, and whether it was shown.
    placed: Option<(i32, i32, i32, i32, bool)>,
    /// Its zoom as last reported, in percent.
    zoom: u32,
    /// Its persona's jar, and whether that lives in memory (a burner).
    jar: String,
    burner: bool,
    /// What it carries for its persona's identity ([`ViewOptions::identity`]).
    identity: String,
    /// The address it loads once its browser is set up (`identity::attach`).
    first: Option<String>,
    /// A copy of its browser's `extra_info`, for its pages' popup windows (D162).
    extra: Option<DictionaryValue>,
    /// Its page was hidden for Chromium once ([`hide_unshown`]), or shown.
    seen_by_chromium: bool,
    /// [`hide_unshown`] hid its page, and it has not been shown since: its window must be
    /// hidden once while Chromium watches before a show reaches the page ([`place`]).
    hidden_by_devtools: bool,
}

impl State {
    fn tab_mut(&mut self, view: ViewId) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.view == view)
    }

    fn win(&mut self, shell: ViewId) -> Option<&mut Win> {
        self.windows.iter_mut().find(|w| w.shell == shell)
    }

    /// `window` if there is such a window, else the first.
    fn window_for(&self, window: ViewId) -> ViewId {
        match self.windows.iter().any(|w| w.shell == window) {
            true => window,
            false => self.windows.first().map_or(window, |w| w.shell),
        }
    }

    /// The window a shell, a tab or a list is in.
    fn window_of(&self, view: ViewId) -> Option<ViewId> {
        let tab = self.tabs.iter().find(|t| t.view == view).map(|t| t.window);
        tab.or_else(|| {
            let mut wins = self.windows.iter();
            let win = wins.find(|w| w.shell == view || w.popups.iter().any(|p| p.view == view));
            win.map(|w| w.shell)
        })
    }

    fn popup_mut(&mut self, view: ViewId) -> Option<&mut Popup> {
        let mut popups = self.windows.iter_mut().flat_map(|w| w.popups.iter_mut());
        popups.find(|p| p.view == view)
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// Runs `f` on the engine state. Inside `f`, use CEF's plain getters only (`host`,
/// `window_handle`): anything that acts may call straight back into a handler that needs the
/// state too. Copy out what you need, then act.
fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|state| match state.try_borrow_mut() {
        Ok(mut state) => Some(f(&mut state)),
        Err(_) => {
            error!("engine state re-entered; call dropped");
            None
        }
    })
}

fn tab_browser(view: ViewId) -> Option<Browser> {
    with(|s| s.tab_mut(view)?.browser.clone()).flatten()
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn next_id() -> ViewId {
    ViewId(LAST_ID.fetch_add(1, Ordering::Relaxed) + 1)
}

fn cs(s: &str) -> CefString {
    CefString::from(s)
}

type BoxFn = Box<dyn FnOnce() + Send>;

wrap_task! {
    struct FnTask {
        f: Arc<Mutex<Option<BoxFn>>>,
    }

    impl Task {
        fn execute(&self) {
            let f = lock(&self.f).take();
            if let Some(f) = f {
                f();
            }
        }
    }
}

/// Runs `f` on the UI thread, after the current callback has returned.
fn post(f: impl FnOnce() + Send + 'static) {
    let mut task = FnTask::new(Arc::new(Mutex::new(Some(Box::new(f)))));
    post_task(ThreadId::UI, Some(&mut task));
}

/// Runs `f` on `thread` after `ms` milliseconds.
fn post_delayed(thread: ThreadId, ms: i64, f: impl FnOnce() + Send + 'static) {
    let mut task = FnTask::new(Arc::new(Mutex::new(Some(Box::new(f)))));
    post_delayed_task(thread, Some(&mut task), ms);
}

/// Reports tabs whose zoom changed. ponytail: CEF has no zoom-changed callback, and Ctrl+wheel
/// and per-site zoom change it behind our back, so this runs every half second while the window
/// lives; an event replaces it if CEF ever gets one.
fn watch_zoom() {
    if with(|s| s.window_gone) != Some(false) {
        return;
    }
    check_zoom();
    post_delayed(ThreadId::UI, 500, watch_zoom);
}

fn check_zoom() {
    let hosts: Vec<(ViewId, u32, BrowserHost)> = with(|s| {
        s.tabs
            .iter()
            .filter_map(|t| Some((t.view, t.zoom, t.browser.as_ref()?.host()?)))
            .collect()
    })
    .unwrap_or_default();
    for (view, old, host) in hosts {
        let percent = zoom_percent(host.zoom_level());
        if percent != old {
            with(|s| s.tab_mut(view).map(|t| t.zoom = percent));
            emit(EngineEvent::ZoomChanged { view, percent });
        }
    }
}

fn emit(event: EngineEvent) {
    post(move || {
        if let Some(delegate) = DELEGATE.get() {
            delegate.on_event(event);
        }
    });
}

// ---------------------------------------------------------------------------------------------
// Placing tab windows.

/// Shell DIP to the window's client pixels: the smallest pixel rectangle that covers it, at the
/// scale of the window's display, which is the scale Chromium draws the shell at.
///
/// Not through screen coordinates: `View::convert_point_to_screen` leaves out the window
/// frame (the result is one title bar too high and one border too far left), so
/// `display_convert_screen_rect_to_pixels` gets the wrong input. The shell fills the client
/// area (our fill layout), so shell DIP already are client DIP.
fn to_client_pixels(window: &Window, r: DipRect) -> cef::Rect {
    let scale = window.display().map_or(1.0, |d| d.device_scale_factor());
    let px = |dip: i32, round: fn(f32) -> f32| round(dip as f32 * scale) as i32;
    let (x, y) = (px(r.x, f32::floor), px(r.y, f32::floor));
    cef::Rect {
        x,
        y,
        width: px(r.x + r.width, f32::ceil) - x,
        height: px(r.y + r.height, f32::ceil) - y,
    }
}

fn place(view: ViewId) {
    let popup = with(|s| {
        let win = (s.windows.iter()).find(|w| w.popups.iter().any(|p| p.view == view))?;
        let popup = win.popups.iter().find(|p| p.view == view)?;
        let window = win.window.clone()?;
        Some((
            window,
            popup.browser.as_ref()?.host()?,
            popup.bounds,
            popup.visible,
        ))
    })
    .flatten();
    if let Some((window, host, bounds, visible)) = popup {
        let rect = to_client_pixels(&window, bounds);
        win::place_popup(host.window_handle(), window.window_handle(), &rect, visible);
        host.was_hidden((!visible) as i32);
        return;
    }
    let parts = with(|s| {
        let window = s.tabs.iter().find(|t| t.view == view)?.window;
        let win = s.win(window)?;
        let (window, hidden) = (win.window.clone()?, win.hidden);
        let tab = s.tab_mut(view)?;
        let visible = tab.visible && !hidden;
        let kick = visible && std::mem::take(&mut tab.hidden_by_devtools);
        Some((
            window,
            tab.browser.as_ref()?.host()?,
            tab.bounds,
            visible,
            kick,
        ))
    })
    .flatten();
    let Some((window, host, bounds, visible, kick)) = parts else {
        return;
    };
    let rect = to_client_pixels(&window, bounds);
    // Only when something changed. Moving the window calls this for every tab; putting a tab's
    // window where it already is, and telling its browser again that it shows, made the page
    // flash black on every step of a drag.
    let placed = (rect.x, rect.y, rect.width, rect.height, visible);
    let unchanged = with(|s| {
        let tab = s.tab_mut(view)?;
        let same = tab.placed == Some(placed);
        tab.placed = Some(placed);
        Some(same)
    })
    .flatten();
    if unchanged == Some(true) {
        return;
    }
    debug!("{view:?} placed at {placed:?}");
    // Hiding the window hides the page: Chromium then stops drawing it and slows its timers.
    // (`BrowserHost::was_hidden` does nothing for Chrome style browsers: CEF leaves it
    // unimplemented.)
    // A tab hidden through DevTools before it was ever shown: Chromium's view of its window is
    // still "shown" (the window was hidden before Chromium watched it), so showing the window
    // changes nothing and the page stayed hidden, blank. Shown, hidden and shown again, the
    // window's last change reaches the page (S6, "Tabs that cannot be seen").
    if kick {
        debug!("{view:?} shown for the first time since DevTools hid it");
        win::place_child(host.window_handle(), &rect, true);
        win::place_child(host.window_handle(), &rect, false);
    }
    win::place_child(host.window_handle(), &rect, visible);
}

/// Chromium ignores a hide that comes before a page was first shown: a tab created hidden (the
/// session's other tabs at start, a tab opened in the background) stayed "visible" to it, and
/// ran at full speed, until shown once. At its first document, unless it shows by then, the
/// DevTools lifecycle call hides it directly (`WebContents::WasHidden`), freezing it for a
/// moment on the way (S6, "Tabs that cannot be seen"). Earlier is too early: Chromium makes a
/// new tab visible after `on_after_created`.
fn hide_if_never_shown(view: ViewId) {
    let host = with(|s| {
        let window = s.tabs.iter().find(|t| t.view == view)?.window;
        let hidden = s.win(window)?.hidden;
        let tab = s.tab_mut(view)?;
        let shown = tab.visible && !hidden;
        if tab.seen_by_chromium || shown {
            tab.seen_by_chromium = true;
            return None;
        }
        tab.seen_by_chromium = true;
        tab.hidden_by_devtools = true;
        tab.browser.as_ref()?.host()
    })
    .flatten();
    if let Some(host) = host {
        hide_unshown(&host);
    }
}

fn hide_unshown(host: &BrowserHost) {
    for state in ["frozen", "active"] {
        let mut params = dictionary_value_create();
        if let Some(p) = params.as_mut() {
            p.set_string(Some(&cs("state")), Some(&cs(state)));
        }
        let sent = host.execute_dev_tools_method(
            devtools::message_id(),
            Some(&cs("Page.setWebLifecycleState")),
            params.as_mut(),
        );
        if sent == 0 {
            warn!("could not hide a new tab that is not shown: it runs as if shown until it is");
            return;
        }
    }
}

fn place_all() {
    let views = with(|s| {
        let popups = s.windows.iter().flat_map(|w| w.popups.iter());
        let popups = popups.filter(|p| p.visible).map(|p| p.view);
        s.tabs
            .iter()
            .map(|t| t.view)
            .chain(popups)
            .collect::<Vec<_>>()
    });
    views.unwrap_or_default().into_iter().for_each(place);
}

/// Puts tab `view`'s native window into its window, if both exist: a tab without a browser yet
/// is made there (`create_browser`), and a window not made yet takes its tabs once it is
/// (`on_window_created`).
fn reparent(view: ViewId) {
    let parts = with(|s| {
        let tab = s.tab_mut(view)?;
        tab.placed = None;
        let (window, host) = (tab.window, tab.browser.as_ref()?.host()?);
        Some((s.win(window)?.window.clone()?, host))
    })
    .flatten();
    let Some((window, host)) = parts else {
        return;
    };
    win::set_parent(host.window_handle(), window.window_handle());
    place(view);
    win::raise(host.window_handle());
    host.was_resized();
}

/// A window was moved into `parent`. While the shell is hidden (the window minimized or fully
/// covered), Chromium moves the shell's input window (`Chrome_RenderWidgetHostHWND`, as big as
/// the shell) into a hidden window of its own, and back into ours when the shell shows again.
/// Moved back, it lands on top of the tabs' windows, so the page still shows but its clicks and
/// wheel go to the shell. Put the tabs back on top (S6, "The shell's input window").
fn on_child_moved_in(parent: cef_window_handle_t) {
    let tabs = with(|s| {
        let mut wins = s.windows.iter();
        let win = wins.find(|w| {
            w.window
                .as_ref()
                .is_some_and(|w| w.window_handle().0 == parent.0)
        });
        Some(tab_windows(s, win?.shell))
    })
    .flatten();
    if let Some(tabs) = tabs {
        debug!(
            "a window moved into ours; {} tab windows put back on top",
            tabs.len()
        );
        tabs.into_iter().for_each(|(_, tab)| win::raise(tab));
    }
}

/// A tab is gone: its browser closed, or it closed before it had one. A window's last one takes
/// that window with it.
fn tab_gone(view: ViewId) {
    let parts = with(|s| {
        let gone = s.tabs.iter().find(|t| t.view == view);
        let with_window = gone.map(|t| t.with_window);
        let window = gone.map(|t| t.window);
        let burner = gone.filter(|t| t.burner).map(|t| t.jar.clone());
        s.tabs.retain(|t| t.view != view);
        // A burner's last tab: its context goes, and its memory with it once CEF lets it go.
        if let Some(jar) = burner.filter(|jar| s.tabs.iter().all(|t| t.jar != *jar)) {
            s.jars.remove(&jar);
        }
        let window = window.filter(|&w| s.tabs.iter().all(|t| t.window != w));
        (
            with_window,
            window.is_some(),
            window.and_then(|w| s.win(w)?.window.clone()),
        )
    });
    if let Some((Some(with_window), last, window)) = parts {
        emit(EngineEvent::ViewClosed { view, with_window });
        if let (true, Some(window)) = (last, window) {
            post(move || window.close());
        }
    }
    maybe_quit();
}

fn on_tab_created(view: ViewId) {
    with(|s| s.tab_mut(view).map(|t| t.created = true));
    place(view);
    let parts = with(|s| {
        let tab = s.tab_mut(view)?;
        let focus = std::mem::take(&mut tab.focus_pending);
        Some((focus, tab.closing, tab.browser.as_ref()?.host()?))
    })
    .flatten();
    match parts {
        Some((_, true, host)) => host.close_browser(0),
        Some((true, false, _)) => CefEngine.focus(view),
        _ => {}
    }
}

/// The window handles of `window`'s tabs whose browsers exist.
fn tab_windows(s: &State, window: ViewId) -> Vec<(ViewId, cef_window_handle_t)> {
    s.tabs
        .iter()
        .filter(|t| t.window == window)
        .filter_map(|t| Some((t.view, t.browser.as_ref()?.host()?.window_handle())))
        .collect()
}

/// Moves Win32 keyboard focus from a tab's child window to the shell's window. Views keeps
/// treating the shell as focused while a tab's native window has the real focus, so neither
/// `View::request_focus` nor a click on the shell moves it back by itself.
fn take_focus_from_tabs(window: ViewId) {
    let parts = with(|s| Some((s.win(window)?.window.clone()?, tab_windows(s, window))));
    let Some((window, tabs)) = parts.flatten() else {
        return;
    };
    if tabs.iter().any(|&(_, tab)| win::has_focus(tab)) {
        win::set_focus(window.window_handle());
    }
}

/// Records that the shell has keyboard focus. Needed by hand: Views never tells, because it
/// treats the shell as focused all along, even while a tab's window has the real focus. A click
/// on the shell does not come here: the shell page asks for the keyboard when it wants it
/// (`rpc/focusShell`), after the click, never in the middle of one.
fn shell_focused(window: ViewId) {
    with(|s| s.win(window).map(|w| w.last_focus = Some(window)));
    emit(EngineEvent::FocusChanged(Some(window)));
}

/// Where Win32 keyboard focus is, for the focus log.
fn focus_owner() -> String {
    let parts = with(|s| {
        let windows = s
            .windows
            .iter()
            .filter_map(|w| Some((w.shell, w.window.clone()?)));
        let windows: Vec<_> = windows.collect();
        let tabs: Vec<_> = windows
            .iter()
            .flat_map(|(w, _)| tab_windows(s, *w))
            .collect();
        (windows, tabs)
    });
    let Some((windows, tabs)) = parts else {
        return "?".into();
    };
    if let Some((view, _)) = tabs.iter().find(|&&(_, tab)| win::has_focus(tab)) {
        return format!("tab {view:?}");
    }
    match windows
        .iter()
        .find(|(_, w)| win::has_focus(w.window_handle()))
    {
        Some((shell, _)) => format!("the window of shell {shell:?}"),
        None => "no window of ours".into(),
    }
}

/// The monitors there are now, the primary first, in screen DIP.
fn screens() -> Vec<Screen> {
    let mut displays = vec![None; display_get_count()];
    display_get_alls(Some(&mut displays));
    let primary = display_get_primary().map(|d| d.id());
    let mut screens: Vec<(bool, Screen)> = (displays.into_iter().flatten())
        .map(|d| {
            let screen = Screen {
                bounds: rect(d.bounds()),
                work: rect(d.work_area()),
            };
            (Some(d.id()) != primary, screen)
        })
        .collect();
    screens.sort_by_key(|(other, _)| *other);
    screens.into_iter().map(|(_, s)| s).collect()
}

fn rect(r: cef::Rect) -> DipRect {
    DipRect {
        x: r.x,
        y: r.y,
        width: r.width,
        height: r.height,
    }
}

fn maybe_quit() {
    if with(|s| s.window_gone && s.open_browsers == 0) == Some(true) {
        info!("windows and browsers closed; leaving the message loop");
        quit_message_loop();
    }
}

// ---------------------------------------------------------------------------------------------
// Process-level handlers.

wrap_app! {
    struct RenegadeApp;

    impl App {
        fn on_before_command_line_processing(
            &self,
            process_type: Option<&CefString>,
            command_line: Option<&mut CommandLine>,
        ) {
            let browser_process = process_type.is_none_or(|t| t.to_string().is_empty());
            if let (true, Some(command_line)) = (browser_process, command_line) {
                // D15: load Renegade's own extensions and nothing else. Even an empty list keeps
                // out extensions other programs registered for Chrome.
                let folders = EXTENSIONS.get().map_or_else(String::new, |f| f.join(","));
                if !folders.is_empty() {
                    command_line
                        .append_switch_with_value(Some(&cs("load-extension")), Some(&cs(&folders)));
                }
                command_line.append_switch_with_value(
                    Some(&cs("disable-extensions-except")),
                    Some(&cs(&folders)),
                );
                // No traffic of Chromium's own (ARCHITECTURE §12).
                for (name, value) in quiet::SWITCHES {
                    if value.is_empty() {
                        command_line.append_switch(Some(&cs(name)));
                    } else {
                        command_line.append_switch_with_value(Some(&cs(name)), Some(&cs(value)));
                    }
                }
                // D42: tabs out of sight are frozen, all but the two seen last, with Chromium's
                // own opt-outs (sound, calls, capture, locks: S6) and a few seconds awake every
                // minute. Three pages are protected: the shell's own page counts as one (it is
                // shown whenever a tab is). A feature list given on the command line wins.
                let given = command_line.switch_value(Some(&cs("enable-features")));
                let given = CefString::from(&given).to_string();
                if !given.contains("InfiniteTabsFreezing") {
                    let ours = "InfiniteTabsFreezing:num_protected_tabs/3";
                    let all = if given.is_empty() { ours.to_owned() } else { format!("{given},{ours}") };
                    command_line.append_switch_with_value(Some(&cs("enable-features")), Some(&cs(&all)));
                }
                let given = command_line.switch_value(Some(&cs("disable-features")));
                let features = quiet::disable_features(&CefString::from(&given).to_string());
                command_line.append_switch_with_value(Some(&cs("disable-features")), Some(&cs(&features)));
            }
        }

        // Every process: the renderers must know the scheme too.
        fn on_register_custom_schemes(&self, registrar: Option<&mut SchemeRegistrar>) {
            if let Some(registrar) = registrar {
                scheme::register(registrar);
            }
        }

        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            Some(BrowserProcess::new())
        }

        fn render_process_handler(&self) -> Option<RenderProcessHandler> {
            Some(agent::render_process_handler())
        }
    }
}

wrap_browser_process_handler! {
    struct BrowserProcess;

    impl BrowserProcessHandler {
        // Tabs never use the global context, which is the shell's alone (it serves renegade:// to
        // the shell, S6): each tab uses its persona's, made with the persona's first tab.
        fn on_context_initialized(&self) {
            scheme::serve_shell();
            if let Some(global) = request_context_get_global_context() {
                quiet_preferences(&global);
            }
            watch_zoom();
            emit(EngineEvent::Ready);
        }

        // Browsers that Chrome opens by itself, in windows of its own: tabs opened by extensions
        // or by some Chrome commands (S5). None may be seen.
        fn default_client(&self) -> Option<Client> {
            Some(ChromeMadeClient::new())
        }

        // A second `renegade` started with this profile (a link from another program, D166).
        // Chrome's default would open a window of its own here; the app opens its arguments
        // as tabs of the window the user was in, and brings that window to the front.
        fn on_already_running_app_relaunch(
            &self,
            command_line: Option<&mut CommandLine>,
            current_directory: Option<&CefString>,
        ) -> i32 {
            let mut list = CefStringList::new();
            if let Some(command_line) = command_line {
                command_line.arguments(Some(&mut list));
            }
            emit(EngineEvent::Relaunched {
                args: list.into_iter().collect(),
                cwd: current_directory.map(CefString::to_string).unwrap_or_default(),
            });
            1
        }
    }
}

/// Whether `persona` can name a jar: a direct child of the engine's root, or the engine keeps
/// the persona in memory without a word (S3, rule 1), and never Chromium's own `Default` profile
/// there in any letter case. `renegade-personas` checks the same and more.
fn jar_name(persona: &str) -> bool {
    !persona.is_empty()
        && persona
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && persona != "default"
}

/// Makes `persona`'s request context, on `engine/<persona>/`, or in memory for a burner: an
/// empty `cache_path` gives a context of its own that writes nothing to disk (S3). Its tabs wait
/// until it is ready.
fn open_jar(persona: &str, burner: bool) {
    let Some(dir) = with(|s| s.engine_dir.join(persona)) else {
        return;
    };
    let path = match burner {
        true => String::new(),
        false => dir.to_string_lossy().into_owned(),
    };
    let settings = RequestContextSettings {
        cache_path: cs(&path),
        accept_language_list: cs(&identity::first_language()),
        ..Default::default()
    };
    debug!("opening the jar of persona {persona}");
    request_context_create_context(
        Some(&settings),
        Some(&mut JarReady::new(persona.to_owned(), burner)),
    );
}

/// Creates `view`'s browser on `context`, at the tab's bounds as they are now.
fn create_browser(view: ViewId, mut agent: Option<DictionaryValue>, mut context: RequestContext) {
    let parts = with(|s| {
        let tab = s.tab_mut(view)?;
        let (window, bounds) = (tab.window, tab.bounds);
        let made = s.win(window)?.window.clone();
        if made.is_none() {
            // Its window is still being made: the tab is made once it is (`on_window_created`).
            s.tab_mut(view)?.waiting = Some((agent.take(), context.clone()));
        }
        Some((made, bounds))
    })
    .flatten();
    let (window, bounds) = match parts {
        Some((Some(window), bounds)) => (window, bounds),
        Some((None, _)) => return,
        None => {
            error!("tab {view:?} has no window to go in");
            with(|s| s.tabs.retain(|t| t.view != view));
            return;
        }
    };
    // CEF fills the parent window and shows it at first, whatever these bounds and style say
    // (S6); `on_tab_created` places it again.
    let info = WindowInfo {
        runtime_style: RuntimeStyle::CHROME,
        ..Default::default()
    }
    .set_as_child(window.window_handle(), &to_client_pixels(&window, bounds));
    let created = browser_host_create_browser(
        Some(&info),
        Some(&mut ViewClient::new(view)),
        // Blank: its first page loads once its DevTools session is set up (`identity::attach`).
        Some(&cs("")),
        Some(&BrowserSettings::default()),
        agent.as_mut(),
        Some(&mut context),
    );
    if created != 1 {
        error!("could not create tab {view:?}");
        with(|s| s.tabs.retain(|t| t.view != view));
    }
}

/// Logs an error if a persona's jar directory is still empty once it has been used: a context
/// whose directory the engine does not take keeps everything in memory, silently (S3, rule 1).
fn check_jar(dir: PathBuf) {
    let empty = std::fs::read_dir(&dir).map_or(true, |mut entries| entries.next().is_none());
    if empty {
        error!(
            "a persona's jar is still empty after use; its cookies and storage live in memory only: {}",
            dir.display()
        );
    }
}

wrap_request_context_handler! {
    struct JarReady {
        persona: String,
        burner: bool,
    }

    impl RequestContextHandler {
        // Views cannot be created on a context before this (S3).
        fn on_request_context_initialized(&self, context: Option<&mut RequestContext>) {
            let Some(context) = context else { return };
            scheme::serve_public(context, PUBLIC_HOSTS.get().copied().unwrap_or_default());
            // Chrome's own download bubble would pop up next to the app's list after every
            // download; it can only be reached through that pop-up here (no toolbar).
            set_preference(context, "download_bubble.partial_view_enabled", bool_value(false));
            quiet_preferences(context);
            privacy::apply(context);
            keep_running(context, &with(|s| s.keep_running.clone()).unwrap_or_default());
            let waiting = with(|s| match s.jars.insert(self.persona.clone(), Jar::Ready(context.clone())) {
                Some(Jar::Starting(waiting)) => waiting,
                _ => Vec::new(),
            });
            if let Some(cookies) = with(|s| s.cookies_waiting.remove(&self.persona)).flatten() {
                put_cookies(context, &cookies);
            }
            for (view, agent) in waiting.unwrap_or_default() {
                // A tab closed while it waited is gone without ever having had a browser.
                match with(|s| s.tab_mut(view).map(|t| t.closing)).flatten() {
                    Some(false) => create_browser(view, agent, context.clone()),
                    Some(true) => tab_gone(view),
                    None => {}
                }
            }
            if let Some(dir) = with(|s| s.engine_dir.join(&self.persona)).filter(|_| !self.burner) {
                post_delayed(ThreadId::FILE_BACKGROUND, 30_000, move || check_jar(dir));
            }
        }

        // Pipeline station 2, on the IO thread.
        fn resource_request_handler(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _is_navigation: i32,
            _is_download: i32,
            request_initiator: Option<&CefString>,
            _disable_default_handling: Option<&mut i32>,
        ) -> Option<ResourceRequestHandler> {
            network::resource_request_handler(browser, frame, request, request_initiator)
        }
    }
}

/// Puts imported `cookies` into a jar (D156), and writes it to disk. Counts only in the log.
fn put_cookies(context: &RequestContext, cookies: &[renegade_engine::Cookie]) {
    let Some(manager) = context.cookie_manager(None) else {
        warn!(
            "a jar without a cookie manager: {} cookies not imported",
            cookies.len()
        );
        return;
    };
    let mut set = 0;
    for c in cookies {
        let scheme = if c.secure { "https" } else { "http" };
        let url = format!("{scheme}://{}{}", c.host.trim_start_matches('.'), c.path);
        // A host cookie has no domain: only a domain cookie names one, with its dot.
        let domain = if c.host.starts_with('.') {
            c.host.as_str()
        } else {
            ""
        };
        let cookie = Cookie {
            name: cs(&c.name),
            value: cs(&c.value),
            domain: cs(domain),
            path: cs(&c.path),
            secure: c.secure.into(),
            httponly: c.http_only.into(),
            has_expires: c.expires.is_some().into(),
            expires: Basetime {
                val: c.expires.unwrap_or_default(),
            },
            same_site: match c.same_site {
                1 => CookieSameSite::NO_RESTRICTION,
                2 => CookieSameSite::LAX_MODE,
                3 => CookieSameSite::STRICT_MODE,
                _ => CookieSameSite::UNSPECIFIED,
            },
            ..Default::default()
        };
        if manager.set_cookie(Some(&cs(&url)), Some(&cookie), None) == 1 {
            set += 1;
        }
    }
    manager.flush_store(None);
    info!("import: {set} of {} cookies set", cookies.len());
}

/// Sets a Chrome preference of a request context, or a browser-wide one through the global
/// preference manager.
fn set_preference(manager: &impl ImplPreferenceManager, name: &str, value: Option<Value>) {
    let Some(mut value) = value else { return };
    // Not empty: the binding passes an empty string as a null pointer, and CEF refuses a null
    // `error` before it even looks at the preference.
    let mut error = cs("?");
    if manager.set_preference(Some(&cs(name)), Some(&mut value), Some(&mut error)) == 0 {
        warn!("could not set the preference {name}");
    }
}

fn bool_value(value: bool) -> Option<Value> {
    value_create().filter(|v| v.set_bool(value as i32) != 0)
}

fn string_value(value: &str) -> Option<Value> {
    value_create().filter(|v| v.set_string(Some(&cs(value))) != 0)
}

/// D42: Chromium's freezing spares the tabs of `sites`. Its own per-site opt-out is the discard
/// exceptions of the jar's profile (`FreezingFollowsDiscardOptOut`, on by default): a pattern
/// in the URL blocklist's format (a domain with its subdomains) and when it was added, which
/// only "clear browsing data" reads.
fn keep_running(context: &RequestContext, sites: &[String]) {
    let Some(mut exceptions) = dictionary_value_create() else {
        return;
    };
    for site in sites {
        exceptions.set_string(Some(&cs(site)), Some(&cs("0")));
    }
    let value = value_create().filter(|v| v.set_dictionary(Some(&mut exceptions)) != 0);
    set_preference(
        context,
        "performance_tuning.tab_discarding.exceptions_with_time",
        value,
    );
}

/// The Chrome preferences that would send something by themselves or prompt in the vault's
/// place, off (`quiet`).
fn quiet_preferences(context: &RequestContext) {
    for name in quiet::PREFS_OFF {
        set_preference(context, name, bool_value(false));
    }
}

// ---------------------------------------------------------------------------------------------
// The window and the shell.

wrap_window_delegate! {
    struct ShellWindow {
        id: ViewId,
        shell: BrowserView,
        bounds: Option<WindowBounds>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 1400, height: 900 }
        }

        // Room for the sidebar and a page.
        fn minimum_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 640, height: 400 }
        }
    }

    impl PanelDelegate {}

    // The binding answers "no" (0) for every method not written here, where CEF's own C++
    // default may be "yes": CanResize, CanMaximize and CanMinimize default to true in C++, so
    // leaving them out gave a window that could not be resized, maximized or minimized.
    impl WindowDelegate {
        fn can_resize(&self, _window: Option<&mut Window>) -> i32 {
            1
        }

        fn can_maximize(&self, _window: Option<&mut Window>) -> i32 {
            1
        }

        fn can_minimize(&self, _window: Option<&mut Window>) -> i32 {
            1
        }

        // No title bar: the shell draws its own in the tab strip or the top bar, with the
        // window's buttons, and says where it can be dragged (D160). Views keeps the resizing
        // border, the snap and the system menu.
        fn is_frameless(&self, _window: Option<&mut Window>) -> i32 {
            1
        }

        // Where the window was last time; empty (the default place) the first time.
        fn initial_bounds(&self, _window: Option<&mut Window>) -> cef::Rect {
            self.bounds.map_or_else(cef::Rect::default, |b| cef::Rect {
                x: b.x,
                y: b.y,
                width: b.width,
                height: b.height,
            })
        }

        fn initial_show_state(&self, _window: Option<&mut Window>) -> ShowState {
            if self.bounds.is_some_and(|b| b.maximized) {
                ShowState::MAXIMIZED
            } else {
                ShowState::NORMAL
            }
        }

        fn on_window_created(&self, window: Option<&mut Window>) {
            let Some(window) = window else { return };
            window.set_to_fill_layout();
            window.add_child_view(Some(&mut View::from(&self.shell)));
            window.set_title(Some(&cs("Renegade")));
            // The title bar's icon (16 px at 1x) and the taskbar's (32 px), from Renegade's .ico.
            window.set_window_icon(icon(&[(1.0, 16), (1.5, 24), (2.0, 32)]).as_mut());
            let app_icon = [(1.0, 32), (1.5, 48), (2.0, 64), (4.0, 128)];
            window.set_window_app_icon(icon(&app_icon).as_mut());
            let first = with(|s| {
                if let Some(w) = s.win(self.id) {
                    w.window = Some(window.clone());
                }
                s.windows.iter().filter(|w| w.window.is_some()).count() == 1
            });
            // The watch is for the whole process: once.
            if first == Some(true) && !win::watch_new_children() {
                warn!("cannot watch the window's children: a page may stop taking clicks after the window was hidden");
            }
            window.show();
            // Tabs that came before their window: made, or moved, here now.
            let id = self.id;
            let tabs = with(|s| {
                let mine = s.tabs.iter_mut().filter(|t| t.window == id);
                mine.map(|t| (t.view, t.waiting.take())).collect::<Vec<_>>()
            });
            for (view, waiting) in tabs.unwrap_or_default() {
                match waiting {
                    Some((agent, context)) => create_browser(view, agent, context),
                    None => reparent(view),
                }
            }
        }

        fn on_window_destroyed(&self, _window: Option<&mut Window>) {
            with(|s| {
                s.windows.retain(|w| w.shell != self.id);
                s.window_gone = s.windows.is_empty();
            });
            emit(EngineEvent::WindowClosed(self.id));
            maybe_quit();
        }

        // Views gives focus back to its own last focused view, the shell, when the window is
        // activated again; a tab's native window would lose it. Give it back, unless a click is
        // activating the window: that click decides where focus goes, and moving focus in the
        // middle of it would lose the click.
        fn on_window_activation_changed(&self, _window: Option<&mut Window>, active: i32) {
            debug!("window active={active}; win32 focus in {}", focus_owner());
            if active == 0 {
                emit(EngineEvent::FocusChanged(None));
            } else {
                // The window is back in front: an extension's popup (which had it) closes, as
                // in Chrome. The app hears which window has the keyboard now (D140).
                close_extension_popup();
                let last = with(|s| s.win(self.id)?.last_focus).flatten();
                emit(EngineEvent::FocusChanged(Some(last.unwrap_or(self.id))));
            }
            let clicked = win::mouse_button_down();
            let back = with(|s| {
                let win = s.win(self.id)?;
                if active == 0 {
                    win.focus_on_return = win.last_focus;
                    return None;
                }
                win.focus_on_return.take().filter(|_| !clicked)
            })
            .flatten();
            if let Some(view) = back {
                post(move || CefEngine.focus(view));
            }
        }

        // Moving to a monitor with another scale changes every tab's pixel rectangle; a plain move
        // changes none, and `place` then does nothing.
        fn on_window_bounds_changed(&self, window: Option<&mut Window>, bounds: Option<&cef::Rect>) {
            place_all();
            let (Some(window), Some(b)) = (window, bounds) else { return };
            // Full screen is not a place to come back to.
            if window.is_minimized() == 0 && window.is_fullscreen() == 0 {
                let bounds = WindowBounds {
                    x: b.x,
                    y: b.y,
                    width: b.width,
                    height: b.height,
                    maximized: window.is_maximized() != 0,
                    // The monitor it is on, or fills: where it comes back (D165).
                    screen: display_get_matching_bounds(Some(b), 0).map(|d| rect(d.bounds())),
                };
                emit(EngineEvent::WindowChanged { window: self.id, bounds });
            }
        }

        // Close every tab first. Each closes in its own child window, which this window does not
        // hear about, so the last one to go closes this window again (`on_before_close`); then
        // only the shell is left (S6, surprise 6). They close `with_window` only when Renegade
        // quits: closing a window that is not the last closes its tabs as if by hand (D140).
        fn can_close(&self, _window: Option<&mut Window>) -> i32 {
            let id = self.id;
            // A window closed while it cannot be seen (minimized) often took 6 to 35 s to shut
            // down, Chromium's GPU process last to go, against under 3 s with the showing tab
            // shown. So the showing tab shows again first (it cannot be seen anyway), and the
            // close comes half a second later, once Chromium has taken that in. A page that
            // cancels the close leaves it shown until the shell next says whether the window
            // can be seen.
            if with(|s| s.win(id).map(|w| std::mem::take(&mut w.hidden))).flatten() == Some(true) {
                place_all();
                post_delayed(ThreadId::UI, 500, move || {
                    if let Some(window) = with(|s| s.win(id)?.window.clone()).flatten() {
                        window.close();
                    }
                });
                return 0;
            }
            let parts = with(|s| {
                if let Some(w) = s.win(id) {
                    w.closing = true;
                }
                // The last window, or every window closing at once (the taskbar's "Close all
                // windows"): Renegade quits, and the tabs the other windows are still closing
                // close with their window too, to come back next time (D163).
                let last = s.quitting || s.windows.iter().all(|w| w.closing);
                let mut open = Vec::new();
                for t in s.tabs.iter_mut() {
                    if t.window == id {
                        t.with_window = last;
                        open.push(t.view);
                    } else if last && t.closing {
                        t.with_window = true;
                    }
                }
                let closing = !last && !open.is_empty();
                (open.is_empty(), open, s.win(id).map(|w| w.view.clone()), closing)
            });
            let Some((no_tabs, open, shell, closing)) = parts else { return 0 };
            // A window that is not the last, about to close its tabs: kept as it is now (D167). A
            // second try after a page cancelled the close says so again.
            if closing {
                emit(EngineEvent::WindowClosing(id));
            }
            // The list and the panel go with the window: nothing in them asks before they close.
            let popups = with(|s| {
                let popups = s.win(id).map(|w| w.popups.iter());
                let hosts = popups.into_iter().flatten();
                hosts.filter_map(|p| p.browser.as_ref()?.host()).collect::<Vec<_>>()
            });
            for host in popups.unwrap_or_default() {
                host.close_browser(1);
            }
            close_extension_popup();
            popup::close_all(id);
            if no_tabs {
                let host = shell.and_then(|view| view.browser()).and_then(|b| b.host());
                return host.is_none_or(|host| host.try_close_browser() != 0) as i32;
            }
            open.into_iter().for_each(|view| CefEngine.close_view(view));
            0
        }
    }
}

// Braces, not `struct ShellView;`: the binding's unit-struct form of this macro drops the
// `ViewDelegate` block.
wrap_browser_view_delegate! {
    struct ShellView {}

    impl ViewDelegate {}

    impl BrowserViewDelegate {
        // A Views window takes one Chrome style view, ever; tabs need Chrome style, so the shell
        // is Alloy style (D16).
        fn browser_runtime_style(&self) -> RuntimeStyle {
            RuntimeStyle::ALLOY
        }

        // CEF's C++ default; the binding's would be UNKNOWN (see ShellWindow).
        fn chrome_toolbar_type(&self, _browser_view: Option<&mut BrowserView>) -> ChromeToolbarType {
            ChromeToolbarType::NONE
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Per-browser handlers for the shell and the tabs.

wrap_client! {
    struct ViewClient {
        view: ViewId,
    }

    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(ViewLifeSpan::new(self.view))
        }

        fn focus_handler(&self) -> Option<FocusHandler> {
            Some(ViewFocus::new(self.view))
        }

        fn keyboard_handler(&self) -> Option<KeyboardHandler> {
            Some(ViewKeys::new(self.view))
        }

        fn request_handler(&self) -> Option<RequestHandler> {
            Some(ViewRequests::new(self.view))
        }

        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(ViewDisplay::new(self.view))
        }

        fn load_handler(&self) -> Option<LoadHandler> {
            Some(ViewLoad::new(self.view))
        }

        fn command_handler(&self) -> Option<CommandHandler> {
            Some(ChromeCommands::new(self.view))
        }

        fn download_handler(&self) -> Option<DownloadHandler> {
            Some(downloads::ViewDownloads::new(self.view))
        }

        fn context_menu_handler(&self) -> Option<ContextMenuHandler> {
            Some(ViewMenu::new(self.view))
        }

        fn drag_handler(&self) -> Option<DragHandler> {
            Some(ViewDrag::new(self.view))
        }

        // The location question (the shell never asks one).
        fn permission_handler(&self) -> Option<PermissionHandler> {
            Some(permissions::handler(self.view))
        }

        fn on_process_message_received(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _source_process: ProcessId,
            message: Option<&mut ProcessMessage>,
        ) -> ::std::os::raw::c_int {
            agent::message_received(self.view, browser, frame, message).into()
        }
    }
}

// D160: the shell's `app-region: drag` parts are where its frameless window is dragged from
// (and double-clicked to maximize). The shell fills its window, so its coordinates are the
// window's. A tab's regions are not looked at: a page never moves the window.
wrap_drag_handler! {
    struct ViewDrag {
        view: ViewId,
    }

    impl DragHandler {
        fn on_draggable_regions_changed(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            regions: Option<&[DraggableRegion]>,
        ) {
            let window = with(|s| s.windows.iter().find(|w| w.shell == self.view)?.window.clone());
            if let Some(window) = window.flatten() {
                window.set_draggable_regions(Some(regions.unwrap_or_default()));
            }
        }
    }
}

wrap_display_handler! {
    struct ViewDisplay {
        view: ViewId,
    }

    impl DisplayHandler {
        fn on_address_change(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>, url: Option<&CefString>) {
            if frame.is_some_and(|f| f.is_main() != 0) {
                let url = url.map(CefString::to_string).unwrap_or_default();
                emit(EngineEvent::AddressChanged { view: self.view, url });
            }
        }

        fn on_title_change(&self, _browser: Option<&mut Browser>, title: Option<&CefString>) {
            let title = title.map(CefString::to_string).unwrap_or_default();
            emit(EngineEvent::TitleChanged { view: self.view, title });
        }

        // The page's icon, fetched by the tab itself (its persona's context, its cookies, past
        // Shield), never by the shell (D159): the first one the page names, at 32 pixels.
        fn on_favicon_urlchange(&self, browser: Option<&mut Browser>, icon_urls: Option<&mut CefStringList>) {
            // Taken, not cloned: a clone of the borrowed list copies CEF's opaque list, not its
            // pointer, and reads as empty. The empty list left in its place is freed with the wrapper.
            let urls: Vec<String> = icon_urls.map(|u| std::mem::take(u).into_iter().collect()).unwrap_or_default();
            let Some(url) = urls.into_iter().next() else {
                return;
            };
            if let Some(host) = browser.and_then(|b| b.host()) {
                let mut done = ViewFavicon::new(self.view);
                host.download_image(Some(&CefString::from(url.as_str())), 1, 32, 0, Some(&mut done));
            }
        }

        // Page console output stays out of every log unless Chromium's own log is on: handled
        // here, CEF does not log it, whichever process or log file would have taken it.
        fn on_console_message(
            &self,
            _browser: Option<&mut Browser>,
            _level: LogSeverity,
            _message: Option<&CefString>,
            _source: Option<&CefString>,
            _line: i32,
        ) -> i32 {
            (!ENGINE_LOG_ON.load(Ordering::Relaxed)) as i32
        }

        // Chrome style sizes the tab's own window to the screen, but that window is a child of
        // ours: it lands over the shell, offset by the window's place. The app decides what the
        // window does; the tab goes back where the app puts it, even if that rectangle is the
        // one it had.
        fn on_fullscreen_mode_change(&self, _browser: Option<&mut Browser>, fullscreen: i32) {
            let view = self.view;
            with(|s| s.tab_mut(view).map(|t| t.placed = None));
            emit(EngineEvent::FullscreenChanged { view, fullscreen: fullscreen != 0 });
            post(move || {
                with(|s| s.tab_mut(view).map(|t| t.placed = None));
                place(view);
            });
        }
    }
}

wrap_download_image_callback! {
    struct ViewFavicon {
        view: ViewId,
    }

    impl DownloadImageCallback {
        fn on_download_image_finished(&self, _image_url: Option<&CefString>, _status: i32, image: Option<&mut Image>) {
            // The icon as PNG at 1x, with its transparency; none (a 404, not an image): no event.
            // CEF gives nothing without the size's out-parameters, though nothing here needs them.
            let (mut width, mut height) = (0, 0);
            let png = image.and_then(|i| i.as_png(1.0, 1, Some(&mut width), Some(&mut height)));
            let Some(png) = png else {
                return;
            };
            let mut bytes = vec![0; png.size()];
            png.data(Some(&mut bytes), 0);
            emit(EngineEvent::FaviconChanged { view: self.view, png: bytes });
        }
    }
}

wrap_load_handler! {
    struct ViewLoad {
        view: ViewId,
    }

    impl LoadHandler {
        fn on_loading_state_change(&self, _browser: Option<&mut Browser>, loading: i32, can_go_back: i32, can_go_forward: i32) {
            emit(EngineEvent::LoadingChanged {
                view: self.view,
                loading: loading != 0,
                can_go_back: can_go_back != 0,
                can_go_forward: can_go_forward != 0,
            });
        }

        // After a new document committed in the main frame; never for a same-page navigation.
        fn on_load_start(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>, _transition_type: TransitionType) {
            let Some(frame) = frame else {
                return;
            };
            let state = lock(&PAGE_STATE).clone();
            if state.0 > 0 {
                agent::send_state_to(frame, &state);
            }
            if frame.is_main() != 0 {
                hide_if_never_shown(self.view);
                emit(EngineEvent::PageStarted { view: self.view });
            }
        }
    }
}

fn opens_in_background(disposition: WindowOpenDisposition) -> bool {
    disposition == WindowOpenDisposition::NEW_BACKGROUND_TAB
}

/// What a link asking for a new tab or window becomes: a peek for Shift+click (Chromium's
/// `NEW_WINDOW`; ⚠ confirmed live in M4, S6 "Peek"), else a tab.
fn open_event(
    opener: ViewId,
    url: Option<&CefString>,
    disposition: WindowOpenDisposition,
) -> EngineEvent {
    let url = url.map(CefString::to_string).unwrap_or_default();
    if disposition == WindowOpenDisposition::NEW_WINDOW {
        return EngineEvent::PeekRequested { opener, url };
    }
    EngineEvent::OpenRequested {
        opener,
        url,
        background: opens_in_background(disposition),
    }
}

wrap_life_span_handler! {
    struct ViewLifeSpan {
        view: ViewId,
    }

    impl LifeSpanHandler {
        // Links with a target and window.open: never a window of Chrome's, a tab of ours. A
        // clicked scripted popup (sign-in, payment) is a window of its own with its opener
        // (D162).
        fn on_before_popup(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _popup_id: i32,
            target_url: Option<&CefString>,
            _target_frame_name: Option<&CefString>,
            target_disposition: WindowOpenDisposition,
            user_gesture: i32,
            popup_features: Option<&PopupFeatures>,
            window_info: Option<&mut WindowInfo>,
            client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            extra_info: Option<&mut Option<DictionaryValue>>,
            _no_javascript_access: Option<&mut i32>,
        ) -> i32 {
            if popup::wanted(target_disposition, user_gesture)
                && popup::prepare(self.view, popup_features, window_info, client, extra_info).is_some()
            {
                return 0;
            }
            emit(open_event(self.view, target_url, target_disposition));
            1
        }

        // DevTools ("Inspect") would get this tab's client and be taken for the tab itself. It
        // is a window of its own, with a client that only counts it.
        fn on_before_dev_tools_popup(
            &self,
            _browser: Option<&mut Browser>,
            _window_info: Option<&mut WindowInfo>,
            client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            _use_default_window: Option<&mut i32>,
        ) {
            if let Some(client) = client {
                *client = Some(DevToolsClient::new());
            }
        }

        fn on_after_created(&self, browser: Option<&mut Browser>) {
            let Some(browser) = browser else { return };
            let is_tab = with(|s| {
                s.open_browsers += 1;
                if s.windows.iter().any(|w| w.shell == self.view) {
                    scheme::set_shell_browser(browser, self.view);
                }
                s.tab_mut(self.view).map(|t| t.browser = Some(browser.clone())).is_some()
            });
            // Posted: CEF shows the child window after this callback, undoing a hide done now.
            if is_tab == Some(true) {
                let identity = with(|s| s.tab_mut(self.view).map(|t| t.identity.clone())).flatten();
                network::tab_created(browser, self.view, identity.unwrap_or_default());
                let first = with(|s| s.tab_mut(self.view).and_then(|t| t.first.take())).flatten();
                identity::attach(self.view, browser, first.unwrap_or_default());
                let view = self.view;
                post(move || on_tab_created(view));
            }
        }

        fn on_before_close(&self, _browser: Option<&mut Browser>) {
            network::tab_closed(self.view);
            devtools::tab_closed(self.view);
            identity::detach(self.view);
            with(|s| s.open_browsers = s.open_browsers.saturating_sub(1));
            tab_gone(self.view);
        }
    }
}

wrap_focus_handler! {
    struct ViewFocus {
        view: ViewId,
    }

    impl FocusHandler {
        fn on_take_focus(&self, _browser: Option<&mut Browser>, next: i32) {
            emit(EngineEvent::FocusLeaving { view: self.view, forward: next != 0 });
        }

        // CEF gives focus to every new tab window as it shows it. A tab that gets focus while it
        // is hidden or still being created keeps it only if the app asked for that tab; otherwise
        // focus goes back to the view the app wants. Decided here, not by the order in which the
        // posted tasks happen to run.
        fn on_got_focus(&self, _browser: Option<&mut Browser>) {
            let back = with(|s| {
                // A tab, or a shell (never grabbing).
                let tab = s.tabs.iter().find(|t| t.view == self.view);
                let grabbed = tab.is_some_and(|t| !t.visible || !t.created);
                let window = s.window_of(self.view)?;
                let win = s.win(window)?;
                if grabbed && win.wanted_focus != Some(self.view) {
                    return win.wanted_focus.or(win.last_focus);
                }
                win.last_focus = Some(self.view);
                None
            })
            .flatten();
            debug!("{:?} got focus; win32 focus in {}", self.view, focus_owner());
            match back {
                Some(view) => post(move || CefEngine.focus(view)),
                None => emit(EngineEvent::FocusChanged(Some(self.view))),
            }
        }
    }
}

wrap_keyboard_handler! {
    struct ViewKeys {
        view: ViewId,
    }

    impl KeyboardHandler {
        fn on_pre_key_event(
            &self,
            _browser: Option<&mut Browser>,
            event: Option<&KeyEvent>,
            _os_event: Option<&mut sys::MSG>,
            _is_keyboard_shortcut: Option<&mut i32>,
        ) -> i32 {
            let Some(event) = event else { return 0 };
            if event.type_ != KeyEventType::RAWKEYDOWN {
                return 0;
            }
            // Esc gives up a mouse gesture under way, and goes no further.
            if event.windows_key_code == 0x1B && gesture::cancel(self.view) {
                return 1;
            }
            let flag = |f: sys::cef_event_flags_t| event.modifiers & f.0 as u32 != 0;
            let key = Key {
                code: event.windows_key_code as u16,
                ctrl: flag(sys::cef_event_flags_t::EVENTFLAG_CONTROL_DOWN),
                shift: flag(sys::cef_event_flags_t::EVENTFLAG_SHIFT_DOWN),
                alt: flag(sys::cef_event_flags_t::EVENTFLAG_ALT_DOWN),
            };
            DELEGATE.get().is_some_and(|d| d.on_key(self.view, key)) as i32
        }
    }
}

wrap_request_handler! {
    struct ViewRequests {
        view: ViewId,
    }

    impl RequestHandler {
        // A top-level navigation, before its request: the page gets the new site's identity
        // overrides (layer 1). Never cancels in a tab; the shell stays on its pages.
        fn on_before_browse(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            user_gesture: i32,
            is_redirect: i32,
        ) -> i32 {
            let (Some(browser), Some(frame), Some(request)) = (browser, frame, request) else {
                return 0;
            };
            if scheme::is_shell(browser.identifier()) {
                return refuse_outside_shell(request);
            }
            if frame.is_main() != 0 {
                let url = CefString::from(&request.url()).to_string();
                identity::navigating(self.view, browser, &url);
                let (view, redirect, gesture) = (self.view, is_redirect != 0, user_gesture != 0);
                post(move || emit(EngineEvent::Browsing { view, url, redirect, gesture }));
            }
            0
        }

        // Middle click, Ctrl+click and "open in new tab": a tab of ours, not Chrome's.
        fn on_open_urlfrom_tab(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            target_url: Option<&CefString>,
            target_disposition: WindowOpenDisposition,
            _user_gesture: i32,
        ) -> i32 {
            if target_disposition == WindowOpenDisposition::CURRENT_TAB {
                return 0;
            }
            emit(open_event(self.view, target_url, target_disposition));
            1
        }
    }
}

/// The list or a panel over the tabs of `window` ([`Engine::create_popup`],
/// [`Engine::create_panel`]): a top-level window owned by ours, so it stays above our window and
/// the tabs' (S6), with no frame and out of the taskbar. Alloy style, on the shell's context,
/// served the shell's pages like the shell (M4, S6 "Found in M4"). The list is never activated
/// (`WS_EX_NOACTIVATE`); a panel (`keyboard`) is, as it shows (D146).
fn make_popup(window: ViewId, url: &str, keyboard: bool) -> ViewId {
    let view = next_id();
    let parent = with(|s| {
        let win = s.win(window)?;
        win.popups.push(Popup {
            view,
            browser: None,
            bounds: DipRect::default(),
            visible: false,
            keyboard,
        });
        win.window.clone()
    })
    .flatten();
    let Some(parent) = parent else {
        error!("create_popup before its window exists");
        return view;
    };
    let info = WindowInfo {
        runtime_style: RuntimeStyle::ALLOY,
        style: win::POPUP_STYLE,
        ex_style: match keyboard {
            true => win::EXTENSION_POPUP_EX_STYLE,
            false => win::POPUP_EX_STYLE,
        },
        parent_window: parent.window_handle(),
        bounds: cef::Rect {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        },
        ..Default::default()
    };
    let created = browser_host_create_browser(
        Some(&info),
        Some(&mut PopupClient::new(view, window, keyboard)),
        Some(&cs(url)),
        Some(&BrowserSettings::default()),
        None,
        None,
    );
    if created != 1 {
        error!("could not create the popup");
        with(|s| s.win(window).map(|w| w.popups.retain(|p| p.view != view)));
    }
    view
}

// ---------------------------------------------------------------------------------------------
// The list over the tabs ([`Engine::create_popup`]).

wrap_client! {
    struct PopupClient {
        view: ViewId,
        window: ViewId,
        keyboard: bool,
    }

    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(PopupLifeSpan::new(self.view, self.window))
        }

        // A panel takes the keyboard; the list never does.
        fn focus_handler(&self) -> Option<FocusHandler> {
            (!self.keyboard).then(PopupFocus::new)
        }

        fn context_menu_handler(&self) -> Option<ContextMenuHandler> {
            Some(NoMenu::new())
        }

        fn request_handler(&self) -> Option<RequestHandler> {
            Some(PopupRequests::new())
        }
    }
}

wrap_request_handler! {
    struct PopupRequests;

    impl RequestHandler {
        fn on_before_browse(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _user_gesture: i32,
            _is_redirect: i32,
        ) -> i32 {
            request.map_or(1, refuse_outside_shell)
        }
    }
}

/// The shell's browsers never show anything but the shell's pages: a link dropped on them, or a
/// script, would otherwise load a web page where the browser's own controls are (S6). 1 cancels.
fn refuse_outside_shell(request: &mut Request) -> i32 {
    let url = CefString::from(&request.url()).to_string();
    if scheme::shell_page(&url) {
        return 0;
    }
    // The address only at debug: it may be a page the user browses.
    warn!("refused to show a page outside the shell's in the shell");
    debug!("refused in the shell: {url}");
    1
}

wrap_life_span_handler! {
    struct PopupLifeSpan {
        view: ViewId,
        window: ViewId,
    }

    impl LifeSpanHandler {
        fn on_after_created(&self, browser: Option<&mut Browser>) {
            let Some(browser) = browser else { return };
            scheme::set_shell_browser(browser, self.window);
            let view = self.view;
            with(|s| {
                s.open_browsers += 1;
                if let Some(popup) = s.popup_mut(view) {
                    popup.browser = Some(browser.clone());
                }
            });
            // Where the app wants it, which is hidden until it asks otherwise.
            post(move || place(view));
        }

        fn on_before_close(&self, _browser: Option<&mut Browser>) {
            let view = self.view;
            with(|s| {
                s.open_browsers = s.open_browsers.saturating_sub(1);
                for win in &mut s.windows {
                    win.popups.retain(|p| p.view != view);
                }
            });
            maybe_quit();
        }
    }
}

wrap_focus_handler! {
    struct PopupFocus;

    impl FocusHandler {
        // The keyboard stays where it is (the address bar): a click on the list picks a row and
        // takes nothing else.
        fn on_set_focus(&self, _browser: Option<&mut Browser>, _source: FocusSource) -> i32 {
            1
        }
    }
}

wrap_context_menu_handler! {
    struct NoMenu;

    impl ContextMenuHandler {
        fn on_before_context_menu(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _params: Option<&mut ContextMenuParams>,
            model: Option<&mut MenuModel>,
        ) {
            if let Some(model) = model {
                model.clear();
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Chrome's own commands: keyboard shortcuts and menu items of a Chrome style tab.

unsafe extern "C" {
    /// Exported by libcef, missing from the Rust binding. Command numbers change between
    /// Chromium versions; their names do not.
    fn cef_id_for_command_id_name(name: *const c_char) -> i32;
}

/// The Chrome commands that act inside the tab itself. Every other one opens a Chrome window,
/// tab or page (Ctrl+N, Ctrl+Shift+T, history, settings…) and is refused; Renegade's own
/// shortcuts never reach Chrome (`on_pre_key_event`). The context menu shows only these
/// (`trim_menu`).
const IN_TAB_COMMANDS: &[&CStr] = &[
    c"IDC_BACK",
    c"IDC_FORWARD",
    c"IDC_RELOAD",
    c"IDC_RELOAD_BYPASSING_CACHE",
    c"IDC_RELOAD_CLEARING_CACHE",
    c"IDC_STOP",
    c"IDC_PRINT",
    c"IDC_BASIC_PRINT",
    c"IDC_FIND",
    c"IDC_FIND_NEXT",
    c"IDC_FIND_PREVIOUS",
    c"IDC_CLOSE_FIND_OR_STOP",
    c"IDC_ZOOM_PLUS",
    c"IDC_ZOOM_NORMAL",
    c"IDC_ZOOM_MINUS",
    c"IDC_FULLSCREEN",
    c"IDC_CUT",
    c"IDC_COPY",
    c"IDC_PASTE",
    c"IDC_SAVE_PAGE",
    c"IDC_DEV_TOOLS",
    c"IDC_DEV_TOOLS_CONSOLE",
    c"IDC_DEV_TOOLS_INSPECT",
    c"IDC_DEV_TOOLS_TOGGLE",
    c"IDC_CONTENT_CONTEXT_COPY",
    c"IDC_CONTENT_CONTEXT_CUT",
    c"IDC_CONTENT_CONTEXT_PASTE",
    c"IDC_CONTENT_CONTEXT_PASTE_AND_MATCH_STYLE",
    c"IDC_CONTENT_CONTEXT_DELETE",
    c"IDC_CONTENT_CONTEXT_SELECTALL",
    c"IDC_CONTENT_CONTEXT_UNDO",
    c"IDC_CONTENT_CONTEXT_REDO",
    c"IDC_CONTENT_CONTEXT_COPYLINKLOCATION",
    c"IDC_CONTENT_CONTEXT_COPYLINKTEXT",
    c"IDC_CONTENT_CONTEXT_COPYIMAGE",
    c"IDC_CONTENT_CONTEXT_COPYIMAGELOCATION",
    c"IDC_CONTENT_CONTEXT_COPYAVLOCATION",
    c"IDC_CONTENT_CONTEXT_COPYVIDEOFRAME",
    c"IDC_CONTENT_CONTEXT_SAVELINKAS",
    c"IDC_CONTENT_CONTEXT_SAVEIMAGEAS",
    c"IDC_CONTENT_CONTEXT_SAVEAVAS",
    c"IDC_CONTENT_CONTEXT_SAVEVIDEOFRAMEAS",
    c"IDC_CONTENT_CONTEXT_OPENLINKNEWTAB",
    c"IDC_CONTENT_CONTEXT_OPENIMAGENEWTAB",
    c"IDC_CONTENT_CONTEXT_OPENAVNEWTAB",
    c"IDC_CONTENT_CONTEXT_RELOADFRAME",
    c"IDC_CONTENT_CONTEXT_LOAD_IMAGE",
    c"IDC_CONTENT_CONTEXT_LOOP",
    c"IDC_CONTENT_CONTEXT_CONTROLS",
    c"IDC_CONTENT_CONTEXT_ROTATECW",
    c"IDC_CONTENT_CONTEXT_ROTATECCW",
    c"IDC_CONTENT_CONTEXT_PICTUREINPICTURE",
    c"IDC_CONTENT_CONTEXT_EXIT_FULLSCREEN",
    c"IDC_CONTENT_CONTEXT_INSPECTELEMENT",
    c"IDC_CONTENT_CONTEXT_SPELLING_TOGGLE",
    c"IDC_CONTENT_CONTEXT_EMOJI",
    c"IDC_SPELLCHECK_ADD_TO_DICTIONARY",
    c"IDC_SPELLCHECK_SUGGESTION_0",
];

/// The numbers of [`IN_TAB_COMMANDS`] in this Chromium, and the next four spelling suggestions.
fn in_tab_commands() -> &'static [i32] {
    static IDS: OnceLock<Vec<i32>> = OnceLock::new();
    IDS.get_or_init(|| {
        let mut ids = Vec::new();
        for name in IN_TAB_COMMANDS {
            let id = command_id(name);
            if id <= 0 {
                warn!("Chrome command {name:?} is unknown in this engine");
                continue;
            }
            ids.push(id);
            if *name == c"IDC_SPELLCHECK_SUGGESTION_0" {
                ids.extend(id + 1..id + 5);
            }
        }
        ids
    })
}

/// The number of a Chrome command in this Chromium.
fn command_id(name: &CStr) -> i32 {
    // SAFETY: a lookup in a static table of libcef, with a NUL-terminated name.
    unsafe { cef_id_for_command_id_name(name.as_ptr()) }
}

wrap_command_handler! {
    struct ChromeCommands {
        view: ViewId,
    }

    impl CommandHandler {
        fn on_chrome_command(&self, browser: Option<&mut Browser>, command_id: i32, disposition: WindowOpenDisposition) -> i32 {
            // Ctrl+U and "View page source" would open a Chrome tab: a tab of ours instead.
            if command_id == command_id_cached(&VIEW_SOURCE, c"IDC_VIEW_SOURCE") {
                let url = browser
                    .and_then(|b| b.main_frame())
                    .map(|f| CefString::from(&f.url()).to_string())
                    .unwrap_or_default();
                if !url.is_empty() {
                    emit(EngineEvent::OpenRequested {
                        opener: self.view,
                        url: format!("view-source:{url}"),
                        background: false,
                    });
                }
                return 1;
            }
            // Extensions' context-menu entries reach here too (CEF: after OnContextMenuCommand).
            let allowed = in_tab_commands().contains(&command_id)
                || extension_commands().contains(&command_id);
            if !allowed {
                debug!("Chrome command {command_id} (disposition {}) refused", disposition.get_raw());
            }
            (!allowed) as i32
        }

        // CEF's C++ defaults, which the binding would otherwise turn into "no" (see
        // ShellWindow). Renegade's tabs show no Chrome menu or toolbar, but nothing should differ
        // from CEF's behaviour by accident.
        fn is_chrome_app_menu_item_visible(&self, _browser: Option<&mut Browser>, _command_id: i32) -> i32 {
            1
        }

        fn is_chrome_app_menu_item_enabled(&self, _browser: Option<&mut Browser>, _command_id: i32) -> i32 {
            1
        }

        fn is_chrome_page_action_icon_visible(&self, _icon_type: ChromePageActionIconType) -> i32 {
            1
        }

        fn is_chrome_toolbar_button_visible(&self, _button_type: ChromeToolbarButtonType) -> i32 {
            1
        }
    }
}

static VIEW_SOURCE: OnceLock<i32> = OnceLock::new();
static COPY_LINK: OnceLock<i32> = OnceLock::new();

fn command_id_cached(cell: &'static OnceLock<i32>, name: &CStr) -> i32 {
    *cell.get_or_init(|| command_id(name))
}

/// "Save link as" and its kind: the download they start asks where to save it.
fn save_as_commands() -> [i32; 3] {
    static IDS: OnceLock<[i32; 3]> = OnceLock::new();
    *IDS.get_or_init(|| {
        [
            command_id(c"IDC_CONTENT_CONTEXT_SAVELINKAS"),
            command_id(c"IDC_CONTENT_CONTEXT_SAVEIMAGEAS"),
            command_id(c"IDC_CONTENT_CONTEXT_SAVEAVAS"),
        ]
    })
}

/// The command numbers Chrome gives extensions' context-menu entries (`chrome.contextMenus`),
/// an extension's submenu included. Chrome carries them out itself (M9).
fn extension_commands() -> std::ops::RangeInclusive<i32> {
    static IDS: OnceLock<(i32, i32)> = OnceLock::new();
    let (first, last) = *IDS.get_or_init(|| {
        let first = command_id(c"IDC_EXTENSIONS_CONTEXT_CUSTOM_FIRST");
        let last = command_id(c"IDC_EXTENSIONS_CONTEXT_CUSTOM_LAST");
        // ponytail: Chromium's range is 1,000 wide; the lookup of its end is only a check.
        match (first > 0, last > first) {
            (false, _) => (1, 0), // unknown: none kept
            (true, true) => (first, last),
            (true, false) => (first, first + 1000),
        }
    });
    first..=last
}

/// Leaves in a tab's context menu only what acts inside the tab ([`IN_TAB_COMMANDS`]),
/// "View page source" (a tab of ours) and the extensions' entries. Gone: new window, incognito,
/// other profiles, casting, QR codes, Google search and Lens, sending to devices, and whatever a
/// future Chromium adds, with every other submenu. Then no separator at either end or twice in
/// a row.
fn trim_menu(model: &MenuModel) {
    let keep = in_tab_commands();
    let view_source = command_id_cached(&VIEW_SOURCE, c"IDC_VIEW_SOURCE");
    let extension = extension_commands();
    for i in (0..model.count()).rev() {
        let id = model.command_id_at(i);
        let drop = match model.type_at(i) {
            MenuItemType::SEPARATOR => false,
            _ if extension.contains(&id) => false,
            MenuItemType::SUBMENU => true,
            _ => id != view_source && !keep.contains(&id),
        };
        if drop {
            model.remove_at(i);
        }
    }
    let mut i = 0;
    let mut after_separator = true;
    while i < model.count() {
        let separator = model.type_at(i) == MenuItemType::SEPARATOR;
        if separator && after_separator {
            model.remove_at(i);
            continue;
        }
        after_separator = separator;
        i += 1;
    }
    if model.count() > 0 && model.type_at(model.count() - 1) == MenuItemType::SEPARATOR {
        model.remove_at(model.count() - 1);
    }
}

wrap_context_menu_handler! {
    struct ViewMenu {
        view: ViewId,
    }

    impl ContextMenuHandler {
        fn on_before_context_menu(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _params: Option<&mut ContextMenuParams>,
            model: Option<&mut MenuModel>,
        ) {
            let Some(model) = model else { return };
            // A mouse gesture was drawn with the right button: no menu (D174).
            if !gesture::menu_allowed(self.view) {
                model.clear();
                return;
            }
            trim_menu(model);
        }

        // Chrome carries out every item but one; this notes the ones whose download should ask.
        // "Copy link address" copies the link as Shield would load it (no tracking parameters,
        // no redirect tracker in front), and only the plain link copies itself.
        fn on_context_menu_command(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            params: Option<&mut ContextMenuParams>,
            command_id: i32,
            _event_flags: EventFlags,
        ) -> i32 {
            if save_as_commands().contains(&command_id) {
                with(|s| s.save_as = Some(self.view));
            }
            if command_id == command_id_cached(&COPY_LINK, c"IDC_CONTENT_CONTEXT_COPYLINKLOCATION") {
                let link = params.map(|p| CefString::from(&p.link_url()).to_string());
                let page = browser
                    .and_then(|b| b.main_frame())
                    .map(|f| CefString::from(&f.url()).to_string());
                let cleaned = link.and_then(|link| privacy::clean_link(&link, &page.unwrap_or_default()));
                if let Some(cleaned) = cleaned {
                    return win::copy_text(&cleaned).into();
                }
            }
            0
        }
    }
}

// ---------------------------------------------------------------------------------------------
// DevTools windows.

wrap_client! {
    struct DevToolsClient;

    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(DevToolsLifeSpan::new())
        }
    }
}

wrap_life_span_handler! {
    struct DevToolsLifeSpan;

    impl LifeSpanHandler {
        fn on_after_created(&self, _browser: Option<&mut Browser>) {
            with(|s| s.open_browsers += 1);
        }

        fn on_before_close(&self, _browser: Option<&mut Browser>) {
            with(|s| s.open_browsers = s.open_browsers.saturating_sub(1));
            maybe_quit();
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Browsers Chrome made by itself.

wrap_client! {
    struct ChromeMadeClient;

    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(ChromeMadeLifeSpan::new())
        }

        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(ChromeMadeDisplay::new())
        }
    }
}

wrap_life_span_handler! {
    struct ChromeMadeLifeSpan;

    impl LifeSpanHandler {
        // Hidden at once; taken over as a Renegade tab as soon as its address is known (S5:
        // `chrome.tabs.create`, the options page). One that never gets an address is closed.
        fn on_after_created(&self, browser: Option<&mut Browser>) {
            with(|s| s.open_browsers += 1);
            let Some(browser) = browser.map(|b| b.clone()) else { return };
            let Some(host) = browser.host() else { return };
            win::hide_top_level(host.window_handle());
            // The spike's way (S5), in case no address change comes: the address after 1.5 s.
            post_delayed(ThreadId::UI, 1500, move || {
                let url = browser.main_frame().map(|f| CefString::from(&f.url()).to_string());
                adopt(&browser, url.unwrap_or_default(), true);
            });
        }

        fn on_before_close(&self, browser: Option<&mut Browser>) {
            with(|s| {
                s.open_browsers = s.open_browsers.saturating_sub(1);
                if let Some(browser) = browser {
                    s.adopted.remove(&browser.identifier());
                }
            });
            maybe_quit();
        }
    }
}

wrap_display_handler! {
    struct ChromeMadeDisplay;

    impl DisplayHandler {
        fn on_address_change(&self, browser: Option<&mut Browser>, frame: Option<&mut Frame>, url: Option<&CefString>) {
            if let (Some(browser), true) = (browser, frame.is_some_and(|f| f.is_main() != 0)) {
                adopt(browser, url.map(CefString::to_string).unwrap_or_default(), false);
            }
        }
    }
}

/// Closes a browser Chrome made and asks the app to open `url` as a tab of the persona whose
/// context it has (O16). Once per browser. A blank address waits, unless `last`.
fn adopt(browser: &Browser, url: String, last: bool) {
    let Some(host) = browser.host() else { return };
    let blank = url.is_empty() || url == "about:blank";
    if blank && !last {
        return;
    }
    if with(|s| s.adopted.insert(browser.identifier())) != Some(true) {
        return;
    }
    host.close_browser(1);
    if blank {
        warn!("Chrome opened a window of its own with no address; closed it");
        return;
    }
    let context = host.request_context();
    let persona = with(|s| {
        s.jars
            .iter()
            .find_map(|(persona, jar)| match (jar, &context) {
                (Jar::Ready(jar), Some(context)) => {
                    (jar.is_same(Some(&mut context.clone())) != 0).then(|| persona.clone())
                }
                _ => None,
            })
    });
    match persona.flatten() {
        Some(persona) => emit(EngineEvent::ExtensionTab { persona, url }),
        // The global context is the shell's: an extension there has no persona to open in.
        None => warn!("Chrome opened a window of its own outside any persona; closed it"),
    }
}

// ---------------------------------------------------------------------------------------------
// An extension's popup ([`Engine::open_extension_popup`]).

/// `chrome-extension://<id>/` of an address of an extension's page.
fn extension_origin(url: &str) -> Option<&str> {
    const SCHEME: &str = "chrome-extension://";
    let origin = url.get(..SCHEME.len() + 33)?;
    let id = &origin[SCHEME.len()..origin.len() - 1];
    let id_ok = id.bytes().all(|b| (b'a'..=b'p').contains(&b));
    (origin.starts_with(SCHEME) && origin.ends_with('/') && id_ok).then_some(origin)
}

fn close_extension_popup() {
    let host = with(|s| s.extension_popup.take()?.2?.host()).flatten();
    if let Some(host) = host {
        host.close_browser(1);
    }
}

/// Puts the popup under its button at `width`×`height` DIP, its right edge at the button's, shown
/// and active.
fn place_extension_popup(browser: &Browser, width: i32, height: i32) {
    let parts = with(|s| {
        let (window, anchor, ours) = s.extension_popup.clone()?;
        let same = ours?.is_same(Some(&mut browser.clone())) != 0;
        same.then(|| Some((s.win(window)?.window.clone()?, anchor)))?
    })
    .flatten();
    let (Some((window, anchor)), Some(host)) = (parts, browser.host()) else {
        return;
    };
    let rect = DipRect {
        x: (anchor.x + anchor.width - width).max(0),
        y: anchor.y + anchor.height,
        width,
        height,
    };
    debug!("extension popup at {rect:?} DIP");
    let rect = to_client_pixels(&window, rect);
    win::place_popup(host.window_handle(), window.window_handle(), &rect, true);
    host.was_hidden(0);
    win::activate(host.window_handle());
    host.set_focus(1);
}

wrap_client! {
    struct ExtensionPopupClient {
        origin: String,
        persona: String,
    }

    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(ExtensionPopupLifeSpan::new(self.persona.clone()))
        }

        fn load_handler(&self) -> Option<LoadHandler> {
            Some(ExtensionPopupLoad::new())
        }

        fn request_handler(&self) -> Option<RequestHandler> {
            Some(ExtensionPopupRequests::new(self.origin.clone(), self.persona.clone()))
        }
    }
}

wrap_request_handler! {
    struct ExtensionPopupRequests {
        origin: String,
        persona: String,
    }

    impl RequestHandler {
        // Its own extension's pages only; a link elsewhere opens as a tab of the persona.
        fn on_before_browse(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _user_gesture: i32,
            _is_redirect: i32,
        ) -> i32 {
            let Some(request) = request else { return 1 };
            let url = CefString::from(&request.url()).to_string();
            if url.starts_with(&self.origin) {
                return 0;
            }
            open_from_extension(&self.persona, url);
            1
        }
    }
}

/// A web address an extension's popup opened, as a tab of `persona`; anything else is dropped.
fn open_from_extension(persona: &str, url: String) {
    if url.starts_with("https://") || url.starts_with("http://") {
        emit(EngineEvent::ExtensionTab {
            persona: persona.to_owned(),
            url,
        });
        close_extension_popup();
    } else {
        warn!("an extension popup tried to open a page that is not on the web; refused");
    }
}

wrap_life_span_handler! {
    struct ExtensionPopupLifeSpan {
        persona: String,
    }

    impl LifeSpanHandler {
        fn on_before_popup(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _popup_id: i32,
            target_url: Option<&CefString>,
            _target_frame_name: Option<&CefString>,
            _target_disposition: WindowOpenDisposition,
            _user_gesture: i32,
            _popup_features: Option<&PopupFeatures>,
            _window_info: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            _no_javascript_access: Option<&mut i32>,
        ) -> i32 {
            let url = target_url.map(CefString::to_string).unwrap_or_default();
            open_from_extension(&self.persona, url);
            1
        }

        fn on_after_created(&self, browser: Option<&mut Browser>) {
            let Some(browser) = browser else { return };
            let ours = with(|s| {
                s.open_browsers += 1;
                match s.extension_popup.as_mut() {
                    Some((_, _, slot @ None)) => {
                        *slot = Some(browser.clone());
                        true
                    }
                    _ => false,
                }
            });
            let Some(host) = browser.host() else { return };
            if ours != Some(true) {
                // Closed, or another asked for, before it was made.
                host.close_browser(1);
                return;
            }
        }

        fn on_before_close(&self, browser: Option<&mut Browser>) {
            with(|s| {
                s.open_browsers = s.open_browsers.saturating_sub(1);
                let ours = s.extension_popup.as_ref().and_then(|(_, _, b)| b.clone());
                if let (Some(mut ours), Some(browser)) = (ours, browser)
                    && browser.is_same(Some(&mut ours)) != 0
                {
                    s.extension_popup = None;
                }
            });
            maybe_quit();
        }
    }
}

wrap_load_handler! {
    struct ExtensionPopupLoad;

    impl LoadHandler {
        fn on_load_end(&self, browser: Option<&mut Browser>, frame: Option<&mut Frame>, _status: i32) {
            if let (Some(browser), true) = (browser, frame.is_some_and(|f| f.is_main() != 0)) {
                measure_extension_popup(browser);
            }
        }
    }
}

/// The page's own size, as Chrome sizes a popup: as wide as its content wants (`max-content`),
/// as tall as it then is. CSS pixels, which are DIP at zoom 100 %.
const MEASURE_POPUP: &str = "(() => { const e = document.documentElement, w = e.style.width; \
    e.style.width = 'max-content'; const r = e.getBoundingClientRect(); \
    const size = [Math.ceil(r.width), Math.ceil(Math.max(r.height, e.scrollHeight))]; \
    e.style.width = w; return size; })()";

thread_local! {
    /// The popup's DevTools observer (dropping it removes it), and the number of the measuring
    /// message it waits for.
    static POPUP_MEASURE: RefCell<(Option<Registration>, i32)> = RefCell::default();
}

// CEF's auto-resize (`set_auto_resize_enabled`, `on_auto_resize`) never fires for a windowed
// Alloy browser (checked in M9), so the popup is measured over DevTools once its page has loaded.
// ponytail: measured at load only; a popup that grows later scrolls. Measure again on a
// `ResizeObserver` message if popups that change size turn out common.
fn measure_extension_popup(browser: &Browser) {
    let Some(host) = browser.host() else { return };
    let number = devtools::message_id();
    POPUP_MEASURE.with(|m| {
        let mut m = m.borrow_mut();
        m.0 = host.add_dev_tools_message_observer(Some(&mut PopupMeasured::new()));
        m.1 = number;
    });
    let params = json_params(MEASURE_POPUP);
    let message = format!(r#"{{"id":{number},"method":"Runtime.evaluate","params":{params}}}"#);
    host.send_dev_tools_message(Some(message.as_bytes()));
}

fn json_params(expression: &str) -> String {
    let expression = serde_json::Value::from(expression);
    format!(r#"{{"expression":{expression},"returnByValue":true}}"#)
}

/// `[width, height]` in an answer to [`MEASURE_POPUP`], within Chrome's limits for a popup
/// (`ExtensionPopup::kMinSize` 25×25, `kMaxSize` 800×600).
fn popup_size(answer: &serde_json::Value) -> Option<(i32, i32)> {
    let size = answer["result"]["result"]["value"].as_array()?;
    let side = |i: usize, max: i64| Some(size.get(i)?.as_i64()?.clamp(25, max) as i32);
    Some((side(0, 800)?, side(1, 600)?))
}

wrap_dev_tools_message_observer! {
    struct PopupMeasured;

    impl DevToolsMessageObserver {
        fn on_dev_tools_message(&self, browser: Option<&mut Browser>, message: Option<&[u8]>) -> i32 {
            let Some(answer) = message.and_then(|m| serde_json::from_slice::<serde_json::Value>(m).ok()) else {
                return 0;
            };
            let ours = POPUP_MEASURE.with(|m| answer["id"].as_i64() == Some(i64::from(m.borrow().1)));
            let (true, Some(browser)) = (ours, browser) else { return 0 };
            let browser = browser.clone();
            let (width, height) = popup_size(&answer).unwrap_or((360, 480));
            // Not inside the observer's callback (S4).
            post(move || place_extension_popup(&browser, width, height));
            1
        }
    }
}

/// Renegade's icon (D124): every image in it is a PNG (`scripts/icon.py` makes it).
const ICON: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../packaging/windows/renegade.ico"
));

/// The PNG of `size` px in the .ico `ico`, read from its directory.
fn ico_png(ico: &[u8], size: u32) -> Option<&[u8]> {
    let count = usize::from(u16::from_le_bytes(ico.get(4..6)?.try_into().ok()?));
    (0..count).find_map(|i| {
        let entry = ico.get(6 + i * 16..22 + i * 16)?;
        let side = if entry[0] == 0 {
            256
        } else {
            u32::from(entry[0])
        };
        let word = |at: usize| {
            u32::from_le_bytes([entry[at], entry[at + 1], entry[at + 2], entry[at + 3]])
        };
        let (len, at) = (word(8) as usize, word(12) as usize);
        (side == size).then(|| ico.get(at..at + len)).flatten()
    })
}

/// A CEF image of Renegade's icon at each `(scale, px)` given.
fn icon(scales: &[(f32, u32)]) -> Option<Image> {
    let image = image_create()?;
    for &(scale, px) in scales {
        image.add_png(scale, ico_png(ICON, px));
    }
    Some(image)
}

#[cfg(test)]
mod icon_tests {
    #[test]
    fn every_icon_size_is_a_png() {
        for px in [16, 24, 32, 48, 64, 128, 256] {
            let png = super::ico_png(super::ICON, px).unwrap();
            assert!(png.starts_with(&[0x89, b'P', b'N', b'G']), "{px} px");
        }
        assert!(super::ico_png(super::ICON, 20).is_none());
    }
}

#[cfg(test)]
mod extension_popup_tests {
    use super::extension_origin;

    #[test]
    fn only_an_extensions_page_has_an_origin() {
        let id = "abcdefghijklmnopabcdefghijklmnop";
        let page = format!("chrome-extension://{id}/popup.html");
        assert_eq!(extension_origin(&page), Some(&page[..52]));
        assert_eq!(
            extension_origin("chrome-extension://short/popup.html"),
            None
        );
        assert_eq!(extension_origin(&page.replace('a', "z")), None);
        assert_eq!(extension_origin(&format!("https://{id}.example/")), None);
    }

    #[test]
    fn a_popup_is_sized_within_chromes_limits() {
        let answer =
            |value| serde_json::json!({ "id": 1, "result": { "result": { "value": value } } });
        assert_eq!(
            super::popup_size(&answer(serde_json::json!([260, 140]))),
            Some((260, 140))
        );
        assert_eq!(
            super::popup_size(&answer(serde_json::json!([3000, 1]))),
            Some((800, 25))
        );
        assert_eq!(super::popup_size(&answer(serde_json::json!("no"))), None);
    }
}
