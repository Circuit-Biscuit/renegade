//! S6: the shell UI. One window holds:
//!
//!   shell     Alloy style view on the global context, `renegade://shell/`, filling the window
//!   content   Chrome style views on a persona context, placed where the shell says
//!   dropdown  an overlay view above both, `renegade://shell/dropdown.html`
//!
//! The shell calls Rust with `fetch("renegade://rpc/…")`; Rust pushes events with
//! `renegade.dispatch(…)`. The first content page is an ordinary web page that tries every way
//! to reach `renegade://`. Then two Chrome style content views take turns in the window (O13).
//!
//! `--scheme=isolated|local|plain` picks the scheme's options (default isolated).
//! `--native-bottom` puts native tab windows below the shell instead of above.
//! `--persona-factory` also registers the scheme handler on the persona's context.
//! `--shots` saves pictures of the window to `target/shots/`.
//! `--layout=chrome-first` (default) | `plan` | `overlay` | `native` places the Chrome style
//! content views: before the shell in the child list, after it (refused), as an overlay
//! (refused), or as native child windows (works; the dropdown is then an owned window).

use crate::{
    Pane, Spike, after, arg, create_view, cs,
    server::{self, Req, Resp},
    us, winshot,
};
use cef::*;
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    sync::{Arc, Mutex, atomic::AtomicUsize},
    time::{SystemTime, UNIX_EPOCH},
};

const PORT: u16 = 47816;

/// Browsers allowed to use `renegade://` (the shell and its overlays), by identifier.
static PRIVILEGED: Mutex<Vec<i32>> = Mutex::new(Vec::new());

struct Shell {
    window: Window,
    root: Panel,
    shell: BrowserView,
    tabs: Vec<BrowserView>,
    showing: usize,
    content_rect: Option<Rect>,
    overlay: Option<OverlayController>,
    overlay_view: Option<BrowserView>,
}

thread_local! {
    static SHELL: RefCell<Option<Shell>> = const { RefCell::new(None) };
    /// With `--layout=overlay`: the content view's overlay controller.
    static CONTENT_OVERLAY: RefCell<Option<OverlayController>> = const { RefCell::new(None) };
    /// With `--layout=native`: the tabs as native child windows, a then b.
    static NATIVE: RefCell<Vec<Browser>> = const { RefCell::new(Vec::new()) };
    static PERSONA: RefCell<Option<RequestContext>> = const { RefCell::new(None) };
    /// With `--layout=native`: where the content goes, in the window's client pixels.
    static NATIVE_BOUNDS: RefCell<Option<Rect>> = const { RefCell::new(None) };
    static NATIVE_SHOWING: RefCell<usize> = const { RefCell::new(0) };
}

/// Move a native tab window to the content area, at the bottom of the z-order (below the
/// overlay), shown or hidden. Returns what Windows reports afterwards.
fn place_native(browser: &Browser, visible: bool) -> String {
    use windows::Win32::{
        Foundation::{HWND, RECT},
        UI::WindowsAndMessaging::{
            GetParent, GetWindowRect, HWND_BOTTOM, HWND_TOP, SWP_HIDEWINDOW, SWP_NOACTIVATE,
            SWP_SHOWWINDOW, SetWindowPos,
        },
    };
    let Some(bounds) = NATIVE_BOUNDS.with(|b| b.borrow().clone()) else {
        return "no bounds".into();
    };
    let Some(host) = browser.host() else {
        return "no host".into();
    };
    let hwnd = HWND(host.window_handle().0.cast());
    let flags = SWP_NOACTIVATE
        | if visible {
            SWP_SHOWWINDOW
        } else {
            SWP_HIDEWINDOW
        };
    // SAFETY: positioning a child window of our own.
    unsafe {
        // --native-bottom: below the shell instead (tried: the shell then hides the tabs).
        let order = if arg("native-bottom").is_some() {
            HWND_BOTTOM
        } else {
            HWND_TOP
        };
        let moved = SetWindowPos(
            hwnd,
            Some(order),
            bounds.x,
            bounds.y,
            bounds.width,
            bounds.height,
            flags,
        )
        .is_ok();
        let mut r = RECT::default();
        let _ = GetWindowRect(hwnd, &mut r);
        let parent = GetParent(hwnd).map(|p| p.0 as usize).unwrap_or(0);
        host.was_hidden((!visible) as i32);
        format!(
            "moved={moved} now {}x{} on screen, parent={parent:#x}",
            r.right - r.left,
            r.bottom - r.top
        )
    }
}

fn native() -> bool {
    arg("layout").as_deref() == Some("native")
}

/// Shell coordinates (DIP, relative to the root panel) to the native window's client pixels.
/// ponytail: assumes the monitor's DIP and pixel origins coincide (single monitor at 0,0).
fn to_client_pixels(
    window: &Window,
    root: &Panel,
    rect: &Rect,
) -> windows::Win32::Foundation::RECT {
    let scale = window
        .display()
        .map(|d| d.device_scale_factor())
        .unwrap_or(1.0);
    let mut origin = Point {
        x: rect.x,
        y: rect.y,
    };
    root.convert_point_to_screen(Some(&mut origin));
    let mut p = windows::Win32::Foundation::POINT {
        x: (origin.x as f32 * scale) as i32,
        y: (origin.y as f32 * scale) as i32,
    };
    let hwnd = windows::Win32::Foundation::HWND(window.window_handle().0.cast());
    // SAFETY: plain coordinate conversion on our own window.
    let _ = unsafe { windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut p) };
    windows::Win32::Foundation::RECT {
        left: p.x,
        top: p.y,
        right: p.x + (rect.width as f32 * scale) as i32,
        bottom: p.y + (rect.height as f32 * scale) as i32,
    }
}

/// Create both tabs as Chrome style browsers in native child windows of the shell window.
fn create_native_tabs(rect: Rect) {
    let Some((window, root)) = SHELL.with(|s| {
        s.borrow()
            .as_ref()
            .map(|s| (s.window.clone(), s.root.clone()))
    }) else {
        return;
    };
    let r = to_client_pixels(&window, &root, &rect);
    let bounds = Rect {
        x: r.left,
        y: r.top,
        width: r.right - r.left,
        height: r.bottom - r.top,
    };
    NATIVE_BOUNDS.with(|b| *b.borrow_mut() = Some(bounds.clone()));
    println!(
        "[s6] top-level window handle {:#x}",
        window.window_handle().0 as usize
    );
    let mut persona = PERSONA.with(|p| p.borrow().clone());
    for (i, (tag, url)) in [
        ("tab-a", format!("http://127.0.0.1:{PORT}/web.html")),
        ("tab-b", format!("http://127.0.0.1:{PORT}/tab.html?tab=b")),
    ]
    .into_iter()
    .enumerate()
    {
        let mut info = WindowInfo {
            runtime_style: RuntimeStyle::CHROME,
            ..Default::default()
        }
        .set_as_child(window.window_handle(), &bounds);
        if i == 1 {
            info.style &= !0x1000_0000; // WS_VISIBLE: tab b starts hidden
        }
        let mut client = crate::SpikeClient::new(Spike::S6, tag.to_owned());
        let ok = browser_host_create_browser(
            Some(&info),
            Some(&mut client),
            Some(&cs(&url)),
            Some(&BrowserSettings::default()),
            None,
            persona.as_mut(),
        );
        println!(
            "[s6] native child browser {tag}: create returned {ok}, bounds {}x{} at {},{} (pixels)",
            bounds.width, bounds.height, bounds.x, bounds.y
        );
    }
}

fn show_native(index: usize) {
    NATIVE_SHOWING.with(|n| *n.borrow_mut() = index);
    let tabs = NATIVE.with(|n| n.borrow().clone());
    for (i, browser) in tabs.iter().enumerate() {
        println!(
            "[s6] native tab {i} {}: {}",
            if i == index { "shown" } else { "hidden" },
            place_native(browser, i == index)
        );
    }
}

/// Put the visible content view at `rect` (a child view, or an overlay with --layout=overlay).
fn place_content(view: &BrowserView, rect: &Rect) {
    let overlay = CONTENT_OVERLAY.with(|c| c.borrow().clone());
    match overlay {
        Some(controller) => {
            controller.set_bounds(Some(rect));
            controller.set_visible(1);
        }
        None => view.set_bounds(Some(rect)),
    }
}

// ---------------------------------------------------------------------------------------------
// The scheme. Registered in every process (App::on_register_custom_schemes).

pub fn register_schemes(registrar: &mut SchemeRegistrar) {
    let base = SchemeOptions::STANDARD.get_raw()
        | SchemeOptions::SECURE.get_raw()
        | SchemeOptions::CORS_ENABLED.get_raw()
        | SchemeOptions::FETCH_ENABLED.get_raw();
    // The browser process sets this from --scheme before any child starts (see lib.rs).
    let extra = match std::env::var("RENEGADE_SCHEME").as_deref() {
        Ok("plain") => 0,
        Ok("local") => SchemeOptions::LOCAL.get_raw(),
        _ => SchemeOptions::DISPLAY_ISOLATED.get_raw(),
    };
    registrar.add_custom_scheme(Some(&cs("renegade")), base | extra);
}

// ---------------------------------------------------------------------------------------------
// Start-up and layout.

wrap_request_context_handler! {
    struct PersonaReady;

    impl RequestContextHandler {
        fn on_request_context_initialized(&self, context: Option<&mut RequestContext>) {
            if let Some(context) = context {
                if arg("persona-factory").is_some() {
                    context.register_scheme_handler_factory(Some(&cs("renegade")), None, Some(&mut Factory::new()));
                }
                PERSONA.with(|p| *p.borrow_mut() = Some(context.clone()));
                build(context.clone());
            }
        }
    }
}

pub fn start() {
    server::serve(PORT, serve_web);
    let scheme = std::env::var("RENEGADE_SCHEME").unwrap_or_else(|_| "isolated".into());
    println!("[s6] scheme options: standard, secure, cors, fetch + {scheme}");
    // Global context only: the shell lives there, web pages do not.
    register_scheme_handler_factory(Some(&cs("renegade")), None, Some(&mut Factory::new()));
    request_context_create_context(
        Some(&RequestContextSettings::default()),
        Some(&mut PersonaReady::new()),
    );
}

fn build(persona: RequestContext) {
    let mut shell = Pane::new("shell", "renegade://shell/");
    shell.style = RuntimeStyle::ALLOY;
    let shell = create_view(Spike::S6, &mut shell, false);
    let web = format!("http://127.0.0.1:{PORT}/web.html");
    let tab_b = format!("http://127.0.0.1:{PORT}/tab.html?tab=b");
    let tabs = [("tab-a", web), ("tab-b", tab_b)]
        .into_iter()
        .map(|(tag, url)| {
            let mut pane = Pane::new(tag, &url);
            pane.style = RuntimeStyle::CHROME;
            pane.context = Some(persona.clone());
            create_view(Spike::S6, &mut pane, false)
        })
        .collect();
    let mut delegate = ShellWindow::new(RefCell::new(Some((shell, tabs))));
    window_create_top_level(Some(&mut delegate));
}

wrap_window_delegate! {
    struct ShellWindow {
        parts: RefCell<Option<(BrowserView, Vec<BrowserView>)>>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 1400, height: 860 }
        }
    }

    impl PanelDelegate {}

    impl WindowDelegate {
        fn on_window_created(&self, window: Option<&mut Window>) {
            let (Some(window), Some((shell, tabs))) = (window, self.parts.borrow_mut().take()) else { return };
            // The window fills with one panel that has no layout: we place its children.
            window.set_to_fill_layout();
            let Some(root) = panel_create(Some(&mut RootPanel::new())) else { return };
            window.add_child_view(Some(&mut View::from(&root)));
            // Default: the arrangement that works with one Chrome style tab (see S6 findings).
            let layout = arg("layout").unwrap_or_else(|| "chrome-first".into());
            match layout.as_str() {
                // The Chrome style view first, the Alloy shell after it.
                "chrome-first" => {
                    root.add_child_view(Some(&mut View::from(&tabs[0])));
                    root.add_child_view_at(Some(&mut View::from(&shell)), 0);
                }
                // The content view as an overlay of the window instead of a child.
                "overlay" => {
                    root.add_child_view(Some(&mut View::from(&shell)));
                    let controller = window.add_overlay_view(Some(&mut View::from(&tabs[0])), DockingMode::CUSTOM, 1);
                    println!("[s6] content view as an overlay: {}", controller.is_some());
                    CONTENT_OVERLAY.with(|c| *c.borrow_mut() = controller);
                }
                // Content as native child windows (made once the shell reports where they go).
                "native" => {
                    root.add_child_view(Some(&mut View::from(&shell)));
                }
                // "plan": as ARCHITECTURE first drew it, the shell first and the content view on
                // top. CEF refuses the Chrome style view ("Cannot add multiple Chrome style
                // BrowserViews").
                _ => {
                    root.add_child_view(Some(&mut View::from(&shell)));
                    root.add_child_view(Some(&mut View::from(&tabs[0])));
                }
            }
            if layout != "native" {
                let created = tabs[0].browser().is_some();
                println!("[s6] layout {layout:?}: content view added, browser exists right after: {created}");
            }
            window.set_title(Some(&cs("Renegade spike S6: shell UI")));
            window.show();
            crate::register_window(window);
            SHELL.with(|s| {
                *s.borrow_mut() = Some(Shell {
                    window: window.clone(),
                    root,
                    shell,
                    tabs,
                    showing: 0,
                    content_rect: None,
                    overlay: None,
                    overlay_view: None,
                })
            });
        }

        fn can_close(&self, _window: Option<&mut Window>) -> i32 {
            // Ask every browser, also the tab that is not in the window at the moment.
            SHELL.with(|s| {
                let s = s.borrow();
                let Some(s) = s.as_ref() else { return 1 };
                let mut ok = true;
                let views = std::iter::once(&s.shell).chain(s.tabs.iter()).chain(s.overlay_view.iter());
                let natives = NATIVE.with(|n| n.borrow().clone());
                for host in views.filter_map(|v| v.browser()).chain(natives).filter_map(|b| b.host()) {
                    if host.is_ready_to_be_closed() == 0 {
                        ok &= host.try_close_browser() != 0;
                    }
                }
                ok as i32
            })
        }
    }
}

wrap_panel_delegate! {
    struct RootPanel {}

    impl ViewDelegate {
        // The root panel was resized: the shell fills it, the content view keeps its place.
        fn on_layout_changed(&self, _view: Option<&mut View>, new_bounds: Option<&Rect>) {
            let Some(bounds) = new_bounds else { return };
            let full = Rect { x: 0, y: 0, width: bounds.width, height: bounds.height };
            SHELL.with(|s| {
                if let Some(s) = s.borrow().as_ref() {
                    s.shell.set_bounds(Some(&full));
                    if let Some(rect) = &s.content_rect {
                        place_content(&s.tabs[s.showing], rect);
                    }
                }
            });
        }
    }

    impl PanelDelegate {}
}

/// Show tab `index` in the content area: take the other Chrome style view out of the window
/// first, because a window holds only one.
fn show_tab(index: usize) {
    if native() {
        return show_native(index);
    }
    // Copy what is needed out of SHELL first: adding a child view lays the panel out at once,
    // which calls RootPanel::on_layout_changed, which reads SHELL again.
    let Some((root, old, new, rect)) = SHELL.with(|s| {
        let mut s = s.borrow_mut();
        let s = s.as_mut()?;
        if s.showing == index {
            return None;
        }
        let parts = (
            s.root.clone(),
            s.tabs[s.showing].clone(),
            s.tabs[index].clone(),
            s.content_rect.clone(),
        );
        s.showing = index;
        Some(parts)
    }) else {
        return;
    };
    root.remove_child_view(Some(&mut View::from(&old)));
    // Below the shell in the child list, as at start: the Chrome style view must come before
    // any Alloy style view.
    root.add_child_view_at(Some(&mut View::from(&new)), 0);
    if let Some(rect) = &rect {
        place_content(&new, rect);
    }
    let created = new.browser().is_some();
    println!(
        "[s6] content area now shows tab {index}; its browser exists: {created}; the other still exists: {}",
        old.browser().is_some()
    );
}

fn picture(name: &str) {
    if arg("shots").is_none() {
        return;
    }
    let Some(hwnd) = SHELL.with(|s| {
        s.borrow()
            .as_ref()
            .map(|s| winshot::hwnd_of_window(&s.window))
    }) else {
        return;
    };
    // The owned dropdown window is a window of its own: picture it too.
    let popup = crate::windows()
        .into_iter()
        .find(|w| us(&w.title()).is_empty())
        .map(|w| winshot::hwnd_of_window(&w));
    let path = std::env::current_dir()
        .unwrap()
        .join(format!("target/shots/S6-{name}.png"));
    let name = name.to_owned();
    std::thread::spawn(move || {
        println!(
            "[s6] window picture {name}: {:?}",
            winshot::save(hwnd, &path)
        );
        if let Some(popup) = popup {
            let path = path.with_file_name(format!("S6-{name}-dropdown-window.png"));
            println!(
                "[s6] dropdown window picture: {:?}",
                winshot::save(popup, &path)
            );
        }
    });
}

// ---------------------------------------------------------------------------------------------
// Browser events.

pub fn on_created(browser: &Browser, tag: &str) {
    if tag == "shell" || tag == "dropdown" {
        PRIVILEGED.lock().unwrap().push(browser.identifier());
    }
    if native() && tag.starts_with("tab-") {
        NATIVE.with(|n| n.borrow_mut().push(browser.clone()));
        // Engine-sized at first; put it where the shell wants it once it exists.
        let browser = browser.clone();
        let visible = tag == "tab-a";
        after(300, move || {
            println!(
                "[s6] native {} placed: {}",
                if visible { "tab-a" } else { "tab-b" },
                place_native(&browser, visible)
            )
        });
    }
    println!("[s6] browser {tag} created, id {}", browser.identifier());
}

pub fn on_load_end(browser: &Browser, tag: &str, url: &str) {
    if tag != "shell" || !url.starts_with("renegade://shell/") {
        return;
    }
    // Rust -> UI: push a few events into the shell page.
    for n in 1..=5 {
        let browser = browser.clone();
        after(400 * n, move || {
            let sent = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis();
            if let Some(frame) = browser.main_frame() {
                frame.execute_java_script(
                    Some(&cs(&format!(
                        "renegade.dispatch({{ n: {n}, sentAt: {sent} }})"
                    ))),
                    None,
                    0,
                );
            }
        });
    }
    after(4000, || picture("1-shell-content-dropdown"));
    after(6000, || {
        let tab = if native() {
            NATIVE.with(|n| n.borrow().first().cloned())
        } else {
            SHELL.with(|s| s.borrow().as_ref().and_then(|s| s.tabs[0].browser()))
        };
        if let Some(frame) = tab.and_then(|b| b.main_frame()) {
            frame.load_url(Some(&cs(&format!(
                "http://127.0.0.1:{PORT}/tab.html?tab=a"
            ))));
        }
    });
    after(9000, || show_tab(1));
    after(11000, || picture("2-tab-b"));
    after(15000, || show_tab(0));
    after(17000, || picture("3-tab-a-again"));
}

wrap_window_delegate! {
    struct PopupWindow {
        owner: Window,
        bounds: Rect,
        view: RefCell<Option<BrowserView>>,
    }

    impl ViewDelegate {}

    impl PanelDelegate {}

    impl WindowDelegate {
        fn on_window_created(&self, window: Option<&mut Window>) {
            let (Some(window), Some(view)) = (window, self.view.borrow_mut().take()) else { return };
            window.set_to_fill_layout();
            window.add_child_view(Some(&mut View::from(&view)));
            window.show();
            crate::register_window(window);
            SHELL.with(|s| {
                if let Some(s) = s.borrow_mut().as_mut() {
                    s.overlay_view = Some(view);
                }
            });
        }

        fn is_frameless(&self, _window: Option<&mut Window>) -> i32 {
            1
        }

        fn initial_bounds(&self, _window: Option<&mut Window>) -> Rect {
            self.bounds.clone()
        }

        // Owned by the main window: stays above it and moves to the front with it.
        fn parent_window(&self, _window: Option<&mut Window>, _is_menu: Option<&mut i32>, _can_activate_menu: Option<&mut i32>) -> Option<Window> {
            Some(self.owner.clone())
        }
    }
}

fn open_dropdown(rect: Rect) {
    let mut pane = Pane::new("dropdown", "renegade://shell/dropdown.html");
    pane.style = RuntimeStyle::ALLOY;
    let view = create_view(Spike::S6, &mut pane, false);
    if native() {
        let Some((window, root)) = SHELL.with(|s| {
            s.borrow()
                .as_ref()
                .map(|s| (s.window.clone(), s.root.clone()))
        }) else {
            return;
        };
        let mut origin = Point {
            x: rect.x,
            y: rect.y,
        };
        root.convert_point_to_screen(Some(&mut origin));
        let bounds = Rect {
            x: origin.x,
            y: origin.y,
            width: rect.width,
            height: rect.height,
        };
        let mut delegate = PopupWindow::new(window, bounds, RefCell::new(Some(view)));
        window_create_top_level(Some(&mut delegate));
        println!("[s6] dropdown as a frameless owned window");
        return;
    }
    SHELL.with(|s| {
        let mut s = s.borrow_mut();
        let Some(s) = s.as_mut() else { return };
        let controller =
            s.window
                .add_overlay_view(Some(&mut View::from(&view)), DockingMode::CUSTOM, 0);
        if let Some(controller) = &controller {
            controller.set_bounds(Some(&rect));
            controller.set_visible(1);
        }
        println!("[s6] overlay view added: {}", controller.is_some());
        s.overlay = controller;
        s.overlay_view = Some(view);
    });
}

// ---------------------------------------------------------------------------------------------
// renegade:// requests.

wrap_scheme_handler_factory! {
    struct Factory;

    impl SchemeHandlerFactory {
        fn create(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _scheme_name: Option<&CefString>,
            request: Option<&mut Request>,
        ) -> Option<ResourceHandler> {
            let request = request?;
            let url = us(&request.url());
            let method = us(&request.method());
            let origin = us(&request.header_by_name(Some(&cs("Origin"))));
            let id = browser.as_ref().map(|b| b.identifier());
            let global = browser
                .and_then(|b| b.host())
                .and_then(|h| h.request_context())
                .map(|c| c.is_global() != 0);
            let frame_url = frame.map(|f| us(&f.url())).unwrap_or_default();
            let privileged = id.is_some_and(|id| PRIVILEGED.lock().unwrap().contains(&id));
            println!(
                "[s6 handler] {method} {url} browser={id:?} privileged={privileged} global_context={global:?} frame={frame_url:.50} origin={origin:?}",
            );
            let (status, mime, body, extra) = if privileged {
                route(&url, request)
            } else {
                (403, "text/plain", b"renegade:// is only for the shell".to_vec(), vec![])
            };
            Some(Answer::new(status, mime.to_owned(), Arc::new(body), extra, Arc::default()))
        }
    }
}

fn route(url: &str, request: &mut Request) -> (i32, &'static str, Vec<u8>, Vec<(String, String)>) {
    let rest = url.strip_prefix("renegade://").unwrap_or(url);
    let (host, path) = rest
        .split_once('/')
        .map(|(h, p)| (h, format!("/{p}")))
        .unwrap_or((rest, "/".into()));
    let path = path.split(['?', '#']).next().unwrap_or("/").to_owned();
    let command = match (host, path.as_str()) {
        ("rpc", p) => Some(p.trim_start_matches('/').to_owned()),
        ("shell", p) if p.starts_with("/rpc/") => Some(p["/rpc/".len()..].to_owned()),
        _ => None,
    };
    if let Some(command) = command {
        let body = post_body(request);
        let reply = rpc(&command, &body);
        // Cross-origin from renegade://shell to renegade://rpc: allow exactly that origin.
        let cors = vec![(
            "Access-Control-Allow-Origin".into(),
            "renegade://shell".into(),
        )];
        return (
            200,
            "application/json",
            reply.to_string().into_bytes(),
            cors,
        );
    }
    match path.as_str() {
        "/" => (
            200,
            "text/html",
            include_str!("pages/s6-shell.html").into(),
            vec![],
        ),
        "/dropdown.html" => (
            200,
            "text/html",
            include_str!("pages/s6-dropdown.html").into(),
            vec![],
        ),
        "/frame-probe.html" => (
            200,
            "text/html",
            b"<script>parent.postMessage('renegade frame loaded', '*')</script>".to_vec(),
            vec![],
        ),
        "/probe.js" => (
            200,
            "text/javascript",
            b"window.__renegadeProbe = true;".to_vec(),
            vec![],
        ),
        "/icon.svg" => (
            200,
            "image/svg+xml",
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"/>"#.to_vec(),
            vec![],
        ),
        _ => (404, "text/plain", b"not found".to_vec(), vec![]),
    }
}

fn post_body(request: &mut Request) -> Value {
    let Some(post) = request.post_data() else {
        return Value::Null;
    };
    let mut elements = vec![None; post.element_count()];
    post.elements(Some(&mut elements));
    let mut bytes = Vec::new();
    for element in elements.into_iter().flatten() {
        let mut chunk = vec![0u8; element.bytes_count()];
        element.bytes(chunk.len(), chunk.as_mut_ptr());
        bytes.extend(chunk);
    }
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

/// Runs on the IO thread; anything that touches views is posted to the UI thread.
fn rpc(command: &str, body: &Value) -> Value {
    let rect = || Rect {
        x: body["x"].as_i64().unwrap_or(0) as i32,
        y: body["y"].as_i64().unwrap_or(0) as i32,
        width: body["width"].as_i64().unwrap_or(0) as i32,
        height: body["height"].as_i64().unwrap_or(0) as i32,
    };
    match command {
        "ping" => json!({ "pong": true, "youSent": body }),
        "layout" => {
            let r = rect();
            println!(
                "[s6] shell reports the content area: {}x{} at {},{}",
                r.width, r.height, r.x, r.y
            );
            after(0, move || {
                let first = SHELL.with(|s| {
                    let mut s = s.borrow_mut();
                    let s = s.as_mut()?;
                    if !native() {
                        place_content(&s.tabs[s.showing], &r);
                    }
                    let first = s.content_rect.is_none();
                    s.content_rect = Some(r.clone());
                    Some(first)
                });
                if native() && first == Some(true) {
                    create_native_tabs(r);
                }
            });
            json!({ "ok": true })
        }
        "dropdown" => {
            let r = rect();
            after(0, move || open_dropdown(r));
            json!({ "ok": true })
        }
        _ => json!({ "error": "unknown command" }),
    }
}

wrap_resource_handler! {
    struct Answer {
        status: i32,
        mime: String,
        body: Arc<Vec<u8>>,
        headers: Vec<(String, String)>,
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
                response.set_status(self.status);
                response.set_mime_type(Some(&cs(&self.mime)));
                for (name, value) in &self.headers {
                    response.set_header_by_name(Some(&cs(name)), Some(&cs(value)), 1);
                }
            }
            if let Some(response_length) = response_length {
                *response_length = self.body.len() as i64;
            }
        }

        fn read(&self, data_out: *mut u8, bytes_to_read: i32, bytes_read: Option<&mut i32>, _callback: Option<&mut ResourceReadCallback>) -> i32 {
            use std::sync::atomic::Ordering::Relaxed;
            let pos = self.pos.load(Relaxed);
            let count = (self.body.len() - pos).min(bytes_to_read.max(0) as usize);
            // SAFETY: CEF guarantees `data_out` points at `bytes_to_read` writable bytes.
            unsafe { std::ptr::copy_nonoverlapping(self.body[pos..].as_ptr(), data_out, count) };
            self.pos.store(pos + count, Relaxed);
            if let Some(bytes_read) = bytes_read {
                *bytes_read = count as i32;
            }
            (count > 0) as i32
        }
    }
}

// ---------------------------------------------------------------------------------------------
// What the engine lets through before the handler: navigations to renegade:// from web pages.

pub fn request_handler() -> Option<RequestHandler> {
    Some(Navigations::new())
}

wrap_request_handler! {
    struct Navigations;

    impl RequestHandler {
        fn on_before_browse(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            user_gesture: i32,
            _is_redirect: i32,
        ) -> i32 {
            let url = request.map(|r| us(&r.url())).unwrap_or_default();
            if url.starts_with("renegade://") {
                let id = browser.map(|b| b.identifier());
                let main = frame.map(|f| f.is_main() != 0);
                println!("[s6] on_before_browse {url} browser={id:?} main_frame={main:?} gesture={user_gesture}");
            }
            0
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The ordinary web.

fn serve_web(req: &Req) -> Resp {
    match req.path.as_str() {
        "/web.html" => Resp::html(include_str!("pages/s6-web.html")),
        "/tab.html" => Resp::html(include_str!("pages/s6-tab.html")),
        _ => {
            let mut resp = Resp::new("text/plain", "not found");
            resp.status = 404;
            resp
        }
    }
}
