//! Renegade engine spikes S1 to S9 (S1 to S8 in M0, S9 in M10). Throwaway reference code, not the real workspace:
//! the conventions in AGENTS.md (no `unwrap`, `thiserror`, engine boundary) do not apply here.
//! Findings are written up in `docs/spikes/`.
//!
//! Run from `spikes/`:
//!   cargo run -- --spike=s1 [--url=URL]
//!   cargo run -- --spike=s2 [--baseline | --no-cdp] [--proxy-on-io]
//!   cargo run -- --spike=s3 [--nested] [--windows] [--cef-log]     (run it twice)
//!   cargo run -- --spike=s4 [--forward] [--creep]
//!   cargo run -- --spike=s5 [--crx=FILE] [--except] [--adopt]
//!   cargo run -- --spike=s6 [--layout=chrome-first|plan|overlay|native] [--scheme=isolated|local|plain]
//!   cargo run -- --spike=s7 [--widevine] [--sites]
//!   cargo run -- --spike=s8 [--no-history]
//!   cargo run -- --spike=s9 [--no-close-a]
//! Common switches: `--quit-after=SECS` closes the window by itself, `--verbose` prints every
//! console message instead of only the `SPIKE` lines, `--shots` (S5, S6) saves a picture of
//! each window to `target/shots/`. Each spike's file explains its switches.
//!
//! Sandboxed form on Windows: `cargo build --features sandbox --lib`, copy
//! `target/debug/bootstrapc.exe` to `target/debug/renegade_spikes_lib.exe`, run that.

mod cdp;
mod s1;
mod s2;
mod s3;
mod s4;
mod s5;
mod s6;
mod s7;
mod s8;
mod s9;
mod server;
mod winshot;

use cef::*;
use std::{
    cell::RefCell,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Spike {
    S1,
    S2,
    S3,
    S4,
    S5,
    S6,
    S7,
    S8,
    S9,
}

pub fn cs(s: &str) -> CefString {
    CefString::from(s)
}

pub fn us(s: &CefStringUserfree) -> String {
    CefString::from(s).to_string()
}

/// `--name=value` gives `Some(value)`, a bare `--name` gives `Some("")`.
pub fn arg(name: &str) -> Option<String> {
    let flag = format!("--{name}");
    let prefix = format!("{flag}=");
    std::env::args().find_map(|a| {
        if a == flag {
            Some(String::new())
        } else {
            a.strip_prefix(&prefix).map(str::to_owned)
        }
    })
}

/// Directory for this run's Chromium profile data: `spikes/profile/<name>` (git-ignored).
pub fn profile_dir(name: &str) -> std::path::PathBuf {
    std::env::current_dir().unwrap().join("profile").join(name)
}

type BoxFn = Box<dyn FnOnce() + Send>;

wrap_task! {
    struct FnTask {
        f: Arc<Mutex<Option<BoxFn>>>,
    }

    impl Task {
        fn execute(&self) {
            if let Some(f) = self.f.lock().unwrap().take() {
                f()
            }
        }
    }
}

/// Run `f` on the CEF thread `thread` after `ms` milliseconds.
pub fn post(thread: ThreadId, ms: i64, f: impl FnOnce() + Send + 'static) {
    let mut task = FnTask::new(Arc::new(Mutex::new(Some(Box::new(f)))));
    post_delayed_task(thread, Some(&mut task), ms);
}

/// Run `f` on the UI thread after `ms` milliseconds.
pub fn after(ms: i64, f: impl FnOnce() + Send + 'static) {
    post(ThreadId::UI, ms, f);
}

// ---------------------------------------------------------------------------------------------
// Window: one top-level CEF Views window holding one or more browser views side by side.

thread_local! {
    static WINDOWS: RefCell<Vec<Window>> = const { RefCell::new(Vec::new()) };
    /// Browsers Chrome created in windows of its own (see `default_client`).
    static CHROME_UI: RefCell<Vec<Browser>> = const { RefCell::new(Vec::new()) };
}
static OPEN_BROWSERS: AtomicUsize = AtomicUsize::new(0);

pub struct Pane {
    pub tag: String,
    pub url: String,
    pub context: Option<RequestContext>,
    pub extra_info: Option<DictionaryValue>,
    /// DEFAULT means Chrome style for a pane alone in its window, Alloy style otherwise.
    pub style: RuntimeStyle,
    /// Chrome's own toolbar above a Chrome style view; DEFAULT/UNKNOWN lets CEF decide.
    pub toolbar: ChromeToolbarType,
}

impl Pane {
    pub fn new(tag: &str, url: &str) -> Self {
        Self {
            tag: tag.into(),
            url: url.into(),
            context: None,
            extra_info: None,
            style: RuntimeStyle::DEFAULT,
            toolbar: ChromeToolbarType::default(),
        }
    }
}

wrap_window_delegate! {
    struct WinDelegate {
        title: String,
        views: RefCell<Vec<BrowserView>>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 1500, height: 900 }
        }
    }

    impl PanelDelegate {}

    impl WindowDelegate {
        fn on_window_created(&self, window: Option<&mut Window>) {
            let Some(window) = window else { return };
            // Side by side; a single view goes in a column so Chrome's toolbar can sit above it.
            let single = self.views.borrow().len() == 1;
            let layout = window.set_to_box_layout(Some(&BoxLayoutSettings {
                horizontal: (!single) as i32,
                between_child_spacing: 6,
                cross_axis_alignment: AxisAlignment::STRETCH,
                ..Default::default()
            }));
            for browser_view in self.views.borrow().iter() {
                let mut view = View::from(browser_view);
                window.add_child_view(Some(&mut view));
                if let Some(layout) = &layout {
                    layout.set_flex_for_view(Some(&mut view), 1);
                }
                // A Chrome toolbar exists only once the view is in a window, and the app has
                // to place it itself (CefBrowserView::GetChromeToolbar).
                if let Some(mut toolbar) = browser_view.chrome_toolbar() {
                    window.add_child_view_at(Some(&mut toolbar), 0);
                    toolbar.set_visible(1);
                    window.layout();
                    let size = toolbar.preferred_size();
                    println!("[window] Chrome toolbar placed above the view, preferred {}x{}", size.width, size.height);
                    let toolbar = toolbar.clone();
                    after(3000, move || {
                        let b = toolbar.bounds();
                        println!("[window] Chrome toolbar bounds after layout: {}x{} at {},{} visible={}", b.width, b.height, b.x, b.y, toolbar.is_visible());
                    });
                }
            }
            window.set_title(Some(&cs(&self.title)));
            window.show();
            WINDOWS.with(|w| w.borrow_mut().push(window.clone()));
        }

        fn on_window_destroyed(&self, _window: Option<&mut Window>) {
            self.views.borrow_mut().clear();
            WINDOWS.with(|w| w.borrow_mut().retain(|open| open.is_closed() == 0));
        }

        fn can_close(&self, _window: Option<&mut Window>) -> i32 {
            // Every browser has to agree. can_close is called again as each browser finishes
            // closing, so only ask the ones that have not started.
            // ponytail: with several Alloy style views Chromium still logs one "Observers can
            // only be added once" NOTREACHED at close; the real shell needs a proper
            // multi-browser close sequence (M1).
            let mut ok = true;
            for browser_view in self.views.borrow().iter() {
                if let Some(host) = browser_view.browser().and_then(|b| b.host()) {
                    if host.is_ready_to_be_closed() == 0 {
                        ok &= host.try_close_browser() != 0;
                    }
                }
            }
            ok as i32
        }
    }
}

wrap_browser_view_delegate! {
    pub struct BrowserStyle {
        spike: Spike,
        tag: String,
        style: RuntimeStyle,
        toolbar: ChromeToolbarType,
    }

    impl ViewDelegate {}

    impl BrowserViewDelegate {
        fn browser_runtime_style(&self) -> RuntimeStyle {
            self.style
        }

        fn chrome_toolbar_type(&self, _browser_view: Option<&mut BrowserView>) -> ChromeToolbarType {
            self.toolbar
        }

        // New tabs and windows the engine wants to open (window.open, chrome.tabs.create,
        // the options page): give each its own window.
        fn on_popup_browser_view_created(
            &self,
            _browser_view: Option<&mut BrowserView>,
            popup_browser_view: Option<&mut BrowserView>,
            is_devtools: i32,
        ) -> i32 {
            let Some(popup) = popup_browser_view else { return 0 };
            let url = popup
                .browser()
                .and_then(|b| b.main_frame())
                .map(|f| us(&f.url()))
                .unwrap_or_default();
            println!("[{}] popup browser view created (devtools={is_devtools}) {url}", self.tag);
            let title = format!("popup from {}", self.tag);
            let mut delegate = WinDelegate::new(title, RefCell::new(vec![popup.clone()]));
            window_create_top_level(Some(&mut delegate));
            let _ = self.spike;
            1
        }
    }
}

/// Create the browser view for a pane (not yet in any window).
pub fn create_view(spike: Spike, pane: &mut Pane, alone: bool) -> BrowserView {
    // A window may hold only one Chrome style browser view, so several panes means Alloy style.
    let style = if pane.style == RuntimeStyle::DEFAULT && !alone {
        RuntimeStyle::ALLOY
    } else {
        pane.style
    };
    let mut client = SpikeClient::new(spike, pane.tag.clone());
    let mut delegate = BrowserStyle::new(spike, pane.tag.clone(), style, pane.toolbar);
    browser_view_create(
        Some(&mut client),
        Some(&cs(&pane.url)),
        Some(&BrowserSettings::default()),
        pane.extra_info.as_mut(),
        pane.context.as_mut(),
        Some(&mut delegate),
    )
    .expect("browser_view_create failed")
}

pub fn open_window(title: &str, spike: Spike, mut panes: Vec<Pane>) {
    let alone = panes.len() == 1;
    let views = panes
        .iter_mut()
        .map(|pane| create_view(spike, pane, alone))
        .collect();
    let mut delegate = WinDelegate::new(title.to_owned(), RefCell::new(views));
    window_create_top_level(Some(&mut delegate));
}

/// Track a window created by a spike's own delegate, so `--quit-after` closes it too.
pub fn register_window(window: &Window) {
    WINDOWS.with(|w| w.borrow_mut().push(window.clone()));
}

/// Every open top-level window (UI thread).
pub fn windows() -> Vec<Window> {
    WINDOWS.with(|w| w.borrow().clone())
}

pub fn chrome_ui_browsers() -> Vec<Browser> {
    CHROME_UI.with(|c| c.borrow().clone())
}

pub fn close_windows() {
    // Clone the list first: closing a window calls back into on_window_destroyed.
    let windows = WINDOWS.with(|w| w.borrow().clone());
    windows.iter().for_each(|window| window.close());
    for browser in chrome_ui_browsers() {
        if let Some(host) = browser.host() {
            host.close_browser(1);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Client: per-browser callbacks, dispatched to the active spike.

wrap_client! {
    pub struct SpikeClient {
        spike: Spike,
        tag: String,
    }

    impl Client {
        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(Display::new(self.tag.clone()))
        }

        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(LifeSpan::new(self.spike, self.tag.clone()))
        }

        fn load_handler(&self) -> Option<LoadHandler> {
            Some(Load::new(self.spike, self.tag.clone()))
        }

        fn request_handler(&self) -> Option<RequestHandler> {
            match self.spike {
                Spike::S2 => s2::request_handler(),
                Spike::S4 => s4::request_handler(),
                Spike::S6 => s6::request_handler(),
                Spike::S8 => s8::request_handler(),
                _ => None,
            }
        }

        fn permission_handler(&self) -> Option<PermissionHandler> {
            (self.spike == Spike::S4).then(s4::permission_handler)
        }
    }
}

wrap_display_handler! {
    struct Display {
        tag: String,
    }

    impl DisplayHandler {
        fn on_console_message(
            &self,
            _browser: Option<&mut Browser>,
            _level: LogSeverity,
            message: Option<&CefString>,
            _source: Option<&CefString>,
            _line: i32,
        ) -> i32 {
            let message = message.map(CefString::to_string).unwrap_or_default();
            if message.starts_with("SPIKE") || arg("verbose").is_some() {
                println!("[{}] {message}", self.tag);
            }
            0
        }

        fn on_fullscreen_mode_change(&self, _browser: Option<&mut Browser>, fullscreen: i32) {
            s9::on_fullscreen(&self.tag, fullscreen != 0);
        }
    }
}

wrap_life_span_handler! {
    struct LifeSpan {
        spike: Spike,
        tag: String,
    }

    impl LifeSpanHandler {
        fn on_after_created(&self, browser: Option<&mut Browser>) {
            OPEN_BROWSERS.fetch_add(1, Ordering::SeqCst);
            let Some(browser) = browser else { return };
            if self.tag == "chrome-ui" {
                CHROME_UI.with(|c| c.borrow_mut().push(browser.clone()));
                let in_view = browser_view_get_for_browser(Some(browser)).is_some();
                println!("[chrome-ui] browser created by Chrome itself, in a CEF view: {in_view}");
            }
            match self.spike {
                Spike::S1 => s1::on_created(browser),
                Spike::S2 => s2::on_created(browser),
                Spike::S4 => s4::on_created(browser, &self.tag),
                Spike::S5 => s5::on_created(browser, &self.tag),
                Spike::S6 => s6::on_created(browser, &self.tag),
                Spike::S7 => s7::on_created(browser, &self.tag),
                Spike::S8 => s8::on_created(browser, &self.tag),
                Spike::S9 => s9::on_created(browser, &self.tag),
                _ => {}
            }
        }

        fn on_before_popup(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _popup_id: i32,
            target_url: Option<&CefString>,
            _target_frame_name: Option<&CefString>,
            target_disposition: WindowOpenDisposition,
            user_gesture: i32,
            _popup_features: Option<&PopupFeatures>,
            _window_info: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            _no_javascript_access: Option<&mut i32>,
        ) -> i32 {
            let url = target_url.map(CefString::to_string).unwrap_or_default();
            println!(
                "[{}] on_before_popup {url} disposition={} gesture={user_gesture}",
                self.tag,
                target_disposition.get_raw()
            );
            0
        }

        fn on_before_close(&self, browser: Option<&mut Browser>) {
            if let Some(browser) = browser {
                let mut closing = browser.clone();
                CHROME_UI.with(|c| c.borrow_mut().retain(|b| b.is_same(Some(&mut closing)) == 0));
            }
            if OPEN_BROWSERS.fetch_sub(1, Ordering::SeqCst) == 1 {
                quit_message_loop();
            }
        }
    }
}

wrap_load_handler! {
    struct Load {
        spike: Spike,
        tag: String,
    }

    impl LoadHandler {
        fn on_load_end(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            http_status_code: i32,
        ) {
            let (Some(browser), Some(frame)) = (browser, frame) else { return };
            if frame.is_main() == 0 {
                return;
            }
            println!("[{}] load end {http_status_code} {}", self.tag, us(&frame.url()));
            match self.spike {
                Spike::S1 => s1::on_load_end(browser, frame),
                Spike::S3 => s3::on_load_end(browser, &self.tag),
                Spike::S4 => s4::on_load_end(browser, &us(&frame.url())),
                Spike::S5 => s5::on_load_end(browser, &self.tag, &us(&frame.url())),
                Spike::S6 => s6::on_load_end(browser, &self.tag, &us(&frame.url())),
                Spike::S7 => s7::on_load_end(browser, &self.tag, &us(&frame.url())),
                Spike::S8 => s8::on_load_end(browser, &self.tag, &us(&frame.url())),
                _ => {}
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// App: process-level callbacks. The same executable is every process type (see S1 findings).

wrap_app! {
    struct SpikeApp;

    impl App {
        fn on_before_command_line_processing(
            &self,
            process_type: Option<&CefString>,
            command_line: Option<&mut CommandLine>,
        ) {
            // Only the browser process; its switches are passed on to the children.
            let is_browser = process_type.map(|t| t.to_string().is_empty()).unwrap_or(true);
            if let (true, Some(command_line)) = (is_browser, command_line) {
                if arg("shots").is_some() {
                    // Windows fully covered by other windows stop painting; for pictures of
                    // every window, keep them all painting (S1 surprise 2).
                    disable_feature(command_line, "CalculateNativeWinOcclusion");
                }
                match spike() {
                    Spike::S5 => s5::command_line(command_line),
                    Spike::S7 => s7::command_line(command_line),
                    _ => {}
                }
            }
        }

        // Runs in every process: custom schemes must be known to all of them.
        fn on_register_custom_schemes(&self, registrar: Option<&mut SchemeRegistrar>) {
            if let Some(registrar) = registrar {
                s6::register_schemes(registrar);
            }
        }

        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            Some(BrowserProcess::new())
        }

        fn render_process_handler(&self) -> Option<RenderProcessHandler> {
            Some(s4::render_process_handler())
        }
    }
}

wrap_browser_process_handler! {
    struct BrowserProcess;

    impl BrowserProcessHandler {
        // Browsers that Chrome itself opens in its own windows (chrome.tabs.create, an
        // extension's options page, Chrome UI). Without a client they are unmanaged and keep
        // the process alive.
        fn default_client(&self) -> Option<Client> {
            Some(SpikeClient::new(spike(), "chrome-ui".to_owned()))
        }

        fn on_context_initialized(&self) {
            match spike() {
                Spike::S1 => s1::start(),
                Spike::S2 => s2::start(),
                Spike::S3 => s3::start(),
                Spike::S4 => s4::start(),
                Spike::S5 => s5::start(),
                Spike::S6 => s6::start(),
                Spike::S7 => s7::start(),
                Spike::S8 => s8::start(),
                Spike::S9 => s9::start(),
            }
            if let Some(secs) = arg("quit-after").and_then(|s| s.parse::<i64>().ok()) {
                after(secs * 1000, close_windows);
            }
        }
    }
}

/// Add a feature to `--disable-features`, keeping what is already there.
pub fn disable_feature(command_line: &mut CommandLine, feature: &str) {
    let name = cs("disable-features");
    let existing = CefString::from(&command_line.switch_value(Some(&name))).to_string();
    let value = if existing.is_empty() {
        feature.to_owned()
    } else {
        format!("{existing},{feature}")
    };
    command_line.append_switch_with_value(Some(&name), Some(&cs(&value)));
}

fn spike() -> Spike {
    match arg("spike").as_deref() {
        Some("s2") => Spike::S2,
        Some("s3") => Spike::S3,
        Some("s4") => Spike::S4,
        Some("s5") => Spike::S5,
        Some("s6") => Spike::S6,
        Some("s7") => Spike::S7,
        Some("s8") => Spike::S8,
        Some("s9") => Spike::S9,
        _ => Spike::S1,
    }
}

/// Process entry point for every process type. `sandbox_info` is null when the sandbox is off
/// (the plain executable) and comes from CEF's bootstrap executable when it is on.
pub fn run(sandbox_info: *mut u8) {
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);

    let args = args::Args::new();
    let mut app = SpikeApp::new();

    // S6: child processes register the custom scheme too, and only see the environment.
    if let Some(scheme) = arg("scheme") {
        // SAFETY: still single-threaded here, before CEF starts any thread or process.
        unsafe { std::env::set_var("RENEGADE_SCHEME", scheme) };
    }

    // Sub-processes (renderer, GPU, utility...) are this same executable started with
    // `--type=...`; for them execute_process runs the process and returns its exit code.
    let code = execute_process(Some(args.as_main_args()), Some(&mut app), sandbox_info);
    if code >= 0 {
        std::process::exit(code);
    }

    let spike = spike();
    let root = profile_dir(&format!("{spike:?}").to_lowercase());
    // By default CEF writes a log, including every page's console messages, to
    // <root_cache_path>/chrome_debug.log. S3 turns it off (unless `--cef-log`) so that the
    // "nothing on disk" check is about storage only.
    let quiet = spike == Spike::S3 && arg("cef-log").is_none();
    let settings = Settings {
        no_sandbox: sandbox_info.is_null() as i32,
        root_cache_path: cs(&root.to_string_lossy()),
        log_severity: if quiet {
            LogSeverity::DISABLE
        } else {
            LogSeverity::default()
        },
        ..Default::default()
    };
    println!(
        "[main] browser process, sandbox={}",
        !sandbox_info.is_null()
    );
    let ok = initialize(
        Some(args.as_main_args()),
        Some(&settings),
        Some(&mut app),
        sandbox_info,
    );
    if ok != 1 {
        // Also happens when another instance already owns this root_cache_path.
        eprintln!("cef initialize failed (is another instance using {root:?}?)");
        std::process::exit(1);
    }

    run_message_loop();
    shutdown();
    match spike {
        Spike::S2 => s2::report_at_exit(),
        Spike::S3 => s3::report_after_shutdown(),
        Spike::S5 => s5::report_after_shutdown(),
        Spike::S8 => s8::report_after_shutdown(),
        _ => {}
    }
}

/// Sandboxed entry point on Windows. With the sandbox on, the program is this crate built as
/// a DLL and CEF's `bootstrapc.exe`, renamed to match the DLL, is the executable; it loads the
/// DLL in every process and calls this. Build with `--features sandbox --lib`.
#[cfg(feature = "sandbox")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn RunConsoleMain(
    _argc: i32,
    _argv: *mut *mut std::ffi::c_char,
    sandbox_info: *mut u8,
    _version_info: *mut u8,
) -> i32 {
    run(sandbox_info);
    0
}
