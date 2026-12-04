//! The engine boundary (ARCHITECTURE §7): what the app asks of the web engine, and what the
//! engine tells the app. No CEF here. `renegade-engine-cef` implements [`Engine`] with Chromium;
//! [`FakeEngine`] records calls and replays scripted events, for tests on machines without CEF.
//!
//! Methods arrive with the feature that needs them. Today: windows, each with its shell and tab
//! views (D140), each tab in its persona's jar, navigation, the `renegade://` scheme, Shield's request
//! verdict (layer 1), the page agent (layer 2) and fetching for the app itself. The cookie, body-filter and DevTools hooks in the architecture sketch come
//! with the rest of Shield (M2) and personas (M3).
#![forbid(unsafe_code)]

mod fake;
pub mod gesture;

/// A cookie for [`Engine::set_cookies`]. Its value is a sign-in: zeroized when dropped, and
/// never in `Debug` or a log.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Cookie {
    /// The host it is for; with a leading dot, that domain and its subdomains.
    pub host: String,
    pub name: String,
    pub value: String,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    /// `SameSite`: 0 not said, 1 none, 2 lax, 3 strict.
    pub same_site: u8,
    /// When it expires, in microseconds since 1601 (Chromium's clock); `None` for a cookie of
    /// the session.
    pub expires: Option<i64>,
}

impl Drop for Cookie {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.value);
    }
}

impl std::fmt::Debug for Cookie {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cookie").finish_non_exhaustive()
    }
}

pub use fake::{Call, FakeEngine};

/// One of the app's own requests with a method, headers and a body: a cloud AI provider's API
/// (D79). Like [`Engine::fetch`], through the engine's network with no cookies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
}

/// The answer to an [`AppRequest`], whatever its status.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppAnswer {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Sends [`AppRequest`]s from any thread but the engine's UI thread, and waits for the answer
/// (an error there: the answer would need that thread). For the AI queue's own thread. Every
/// caller is a row in ARCHITECTURE §12.
/// Wakes the app on the engine's UI thread from any other thread: an [`EngineEvent::Woken`]
/// follows. For work done elsewhere (the AI queue's) that the app should look at.
pub type Waker = std::sync::Arc<dyn Fn() + Send + Sync>;

pub type Requester = std::sync::Arc<dyn Fn(AppRequest) -> Result<AppAnswer, String> + Send + Sync>;

/// A view: a shell or a tab. Ids are never reused within a run, and start at 1. A window is
/// named by its shell's view (D140).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ViewId(pub u64);

/// A rectangle in device-independent pixels (DIP), relative to the shell view's top-left
/// corner. The engine turns it into device pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// The window's place on screen, in DIP. When `maximized`, the rectangle is where the window
/// goes when it is restored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowBounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub maximized: bool,
    /// The whole rectangle of the monitor the window was on (maximized: the one it filled), in
    /// screen DIP; `None` when not known (saved before D165).
    pub screen: Option<Rect>,
}

/// A monitor: its whole rectangle and its work area (without the taskbar), in screen DIP.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Screen {
    pub bounds: Rect,
    pub work: Rect,
}

/// Where a window saved at `saved` opens on the monitors there are now, `screens` (the primary
/// first), D165. It goes on the monitor it was on when one with the same rectangle is still
/// there, else on the one its rectangle overlaps most, else on the primary; then it is moved and
/// shrunk to lie inside that monitor's work area, so it is never off-screen. A monitor that
/// changed its scale has another DIP rectangle and counts as gone: the window comes back inside
/// its new work area. A maximized window's restored rectangle is moved the same way, so it
/// maximizes on its own monitor. No monitor known: `saved` as it is.
pub fn place_window(saved: WindowBounds, screens: &[Screen]) -> WindowBounds {
    let overlap = |r: &Rect| {
        let w = (saved.x + saved.width).min(r.x + r.width) - saved.x.max(r.x);
        let h = (saved.y + saved.height).min(r.y + r.height) - saved.y.max(r.y);
        i64::from(w.max(0)) * i64::from(h.max(0))
    };
    let screen = (saved.screen)
        .and_then(|s| screens.iter().find(|m| m.bounds == s))
        .or_else(|| {
            let touched = screens.iter().filter(|m| overlap(&m.work) > 0);
            touched.max_by_key(|m| overlap(&m.work))
        })
        .or(screens.first());
    let Some(screen) = screen else { return saved };
    let a = screen.work;
    let width = saved.width.min(a.width).max(1);
    let height = saved.height.min(a.height).max(1);
    WindowBounds {
        x: saved.x.min(a.x + a.width - width).max(a.x),
        y: saved.y.min(a.y + a.height - height).max(a.y),
        width,
        height,
        maximized: saved.maximized,
        screen: Some(screen.bounds),
    }
}

/// A key press, offered to the app before the page sees it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Key {
    /// Windows virtual-key code. The engine reports these codes on every platform.
    pub code: u16,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// What a new tab view starts with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ViewOptions {
    pub url: String,
    /// The persona whose jar the tab uses: its cookies and storage are in the directory of that
    /// name in the engine's root (S3), which the engine opens the first time a tab asks for it.
    /// Lowercase letters, digits and dashes, never `default`: anything else is refused.
    pub persona: String,
    /// The persona is a burner: its jar lives in memory, nothing of it is written to disk, and
    /// it is gone once its last tab has closed.
    pub burner: bool,
    /// What the persona's tabs carry for its identity (the app's, opaque to the engine: the
    /// identity key and the persona's constant answers, never its seed). The engine gives it,
    /// with the page, to the app's overrides function (layer 1, and the workers' script) and to
    /// its page script in each frame's renderer (layer 2), and puts it on a tab's requests;
    /// empty: none.
    pub identity: String,
    pub bounds: Rect,
    pub visible: bool,
    /// The window it goes in, by its shell's view; one the engine does not know (the default):
    /// the first window.
    pub window: ViewId,
    /// What the page agent starts with in every frame of this tab, before it can ask the app
    /// anything (see [`EngineDelegate::on_agent_message`]).
    pub agent_data: String,
    /// What the app's page script works from in every frame of this tab, in the renderer
    /// process, before the page's own scripts (Shield's scriptlet rules): see
    /// [`Engine::set_page_state`] for what it also gets.
    pub page_rules: String,
}

/// A history or loading command for a tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    Back,
    Forward,
    Reload,
    /// A reload that takes nothing from the cache: every request is asked about again.
    ReloadFresh,
    Stop,
}

/// The window's own buttons, which the shell draws in its title bar (D160).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowButton {
    Minimize,
    /// Maximizes the window, or restores a maximized one.
    Maximize,
    /// Closes the window as its system menu's Close does: its tabs, or Renegade if it is the
    /// last.
    Close,
}

/// A command on a tab's page that the engine's own UI carries out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageCommand {
    /// Shows the engine's find bar in the tab.
    Find,
    /// Shows the engine's print preview in the tab.
    Print,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    /// Mutes the tab's sound: Upkeep's hidden view for good (D148), a tab on the user's word
    /// (D164).
    Mute,
    /// Lets the tab's sound out again (D164).
    Unmute,
}

/// What a download is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadState {
    InProgress,
    Done,
    Failed,
    Cancelled,
}

/// A download, as the engine reports it on every change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Download {
    /// The engine's id for it, unique while the engine runs.
    pub id: u32,
    /// The tab it was started from.
    pub view: ViewId,
    /// Where it comes from (after redirects).
    pub url: String,
    /// Its MIME type as the server said, or empty.
    pub mime: String,
    /// The file's name in the downloads folder (chosen by the engine; it may change once).
    pub name: String,
    /// Where the file is (or will be once finished).
    pub path: std::path::PathBuf,
    pub received: u64,
    /// 0 when the size is not known.
    pub total: u64,
    /// Bytes a second, while it runs.
    pub speed: u64,
    /// Paused by the user ([`DownloadAction::Pause`]); still [`DownloadState::InProgress`].
    pub paused: bool,
    pub state: DownloadState,
}

/// Something the user does with a running download.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadAction {
    Cancel,
    Pause,
    Resume,
}

/// A zoom level as a percentage: the engine's zoom level `level` means a factor of 1.2^level.
pub fn zoom_percent(level: f64) -> u32 {
    (100.0 * 1.2f64.powf(level)).round() as u32
}

/// A request for a `renegade://` URL. The engine asks the app only for requests it allows:
/// from the shell, any `renegade://` URL; from a tab, only the public hosts given at start.
/// Web pages never get here: the engine refuses their loads, frames and fetches of the scheme.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageRequest {
    pub url: String,
    pub method: String,
    pub body: Vec<u8>,
    /// The request comes from a shell (or its window's list), not from a tab.
    pub from_shell: bool,
    /// That shell's window (its view); the default when not from a shell.
    pub window: ViewId,
    /// The URL of the page that made the request (its frame's committed URL, which the page
    /// cannot forge); empty for a navigation with no page before it.
    pub frame_url: String,
    /// That frame is the top one of its tab, not a frame inside a page.
    pub main_frame: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageResponse {
    pub status: u16,
    pub mime: String,
    pub body: Vec<u8>,
    /// Send the body slowly (about 320 KiB a second), like a download from a slow site: for
    /// the hand checks of the download list.
    pub trickle: bool,
    /// Send it as a file to download under this name (`Content-Disposition: attachment`).
    /// The engine downloads `renegade://` only this way, not through a link's `download`.
    pub download_name: Option<String>,
    /// The page's Content-Security-Policy instead of the default one (`renegade://` loads
    /// nothing from elsewhere): Reforge's rebuilt pages, which show the site's images and run
    /// nothing (D96).
    pub csp: Option<&'static str>,
}

/// What a request loads, as the engine reports it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ResourceKind {
    /// A tab's page itself.
    MainFrame,
    /// A frame inside a page.
    SubFrame,
    Stylesheet,
    Script,
    Image,
    Font,
    Media,
    /// `fetch` or `XMLHttpRequest`.
    Xhr,
    /// `navigator.sendBeacon`, `<a ping>`.
    Ping,
    /// Plugins and `<object>`.
    Object,
    /// A shared worker's script (identity layer 2 goes in front of it, D41).
    SharedWorker,
    /// Worker scripts, prefetches, favicons, anything else.
    #[default]
    Other,
}

/// A request a tab (or a worker) is about to send, offered to the app on the engine's IO thread.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Request {
    /// The tab, or `None`: requests from shared workers and service workers arrive with none
    /// (S4).
    pub view: Option<ViewId>,
    pub url: String,
    /// `GET`, `POST`…
    pub method: String,
    /// Who asks: the origin or URL of the frame that made the request (empty if unknown).
    pub source: String,
    /// The tab's page: its main frame's URL (empty without a tab).
    pub page: String,
    pub kind: ResourceKind,
    /// What the tab carries for its persona's identity ([`ViewOptions::identity`]); empty
    /// without a tab.
    pub identity: String,
    /// The referrer the request would carry to another origin, in full: set only where the
    /// page's referrer policy lets its whole address go to other origins (`unsafe-url`,
    /// `no-referrer-when-downgrade`). Under every other policy at most its origin goes, and
    /// this is empty.
    pub referrer: String,
}

/// The app's answer to a [`Request`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Verdict {
    #[default]
    Allow,
    /// Fails as if the host did not exist; the request never leaves.
    Block,
    /// Answered by the engine itself with a harmless stand-in; the request never leaves.
    Redirect(StandIn),
    /// Sent with changes.
    Rewrite(Rewrite),
}

/// What changes in a request that is sent (see [`Verdict::Rewrite`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rewrite {
    /// Another address: the same one without its tracking parameters, or where a redirect
    /// tracker was sending it. The engine redirects the request there, so a page's address bar
    /// shows it.
    pub url: Option<String>,
    /// Another referrer: the page's origin instead of its whole address.
    pub referrer: Option<String>,
    /// The `Sec-GPC: 1` header (Global Privacy Control).
    pub gpc: bool,
    /// Cookies go with the request, and those it brings back are kept. False for a request to
    /// another site than the page's: the engine blocks third-party cookies itself, but not for
    /// a request it changes (found in M2: CEF then handles the request's cookies on its own).
    /// True, with nothing else changed, lets a request to another site have its cookies where
    /// the engine's own blocking would stop them.
    pub cookies: bool,
    /// The response's body goes through [`EngineDelegate::on_response_body`] before the page
    /// gets any of it (pipeline station 5: JSON pruning, HTML filtering).
    pub filter_body: bool,
    /// What came back is reported once the response is complete ([`EngineEvent::Loaded`]), for
    /// a heuristic that judges a request by its answer.
    pub measure: bool,
}

/// A response body the app changed (see [`EngineDelegate::on_response_body`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filtered {
    pub body: Vec<u8>,
    /// What was taken out, for the page ledger: a rule and how many times it applied.
    pub ledger: Vec<(String, u32)>,
}

/// A local answer to a request: an empty script, a 1×1 image, a stub of a library the page
/// expects. Served with status 200 and open to any origin.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StandIn {
    /// `application/javascript`, `image/gif`…
    pub mime: String,
    pub body: std::sync::Arc<[u8]>,
}

/// A frame of a tab's page, as the engine knows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    /// The engine's id for it, unique while the engine runs.
    pub id: String,
    /// The document it shows: the committed URL, which the page cannot forge.
    pub url: String,
    /// The tab's top frame, not a frame inside the page.
    pub main: bool,
    /// The tab's page: its top frame's URL.
    pub page: String,
}

/// What identity layer 1 sets in the engine for a tab's page and for every cross-site frame and
/// worker it starts (docs/specs/personas.md, "How it is implemented"). `None`: the real value.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Overrides {
    /// `navigator.hardwareConcurrency`.
    pub cores: Option<u32>,
    /// What the geolocation API answers, once the page may have it: latitude and longitude.
    pub location: Option<(f64, f64)>,
    /// Identity layer 2's script for the page's workers, run in each before its first statement
    /// (D41); empty: none.
    pub script: String,
}

/// What a page asks the user, through the app (see [`EngineEvent::PermissionAsked`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    /// The geolocation API: where the user is.
    Location,
}

/// The app's answer to a page's question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Allow,
    Deny,
    /// No answer: the page may ask again.
    Dismiss,
}

/// Commands the app sends to the engine. Call them on the thread that delivers
/// [`EngineDelegate`] callbacks (the engine's UI thread).
pub trait Engine {
    /// Opens a browser window with a shell UI, loaded from `shell_url`, filling it, at `bounds`
    /// if they are on a screen. Returns the shell's view, which names the window from then on.
    fn open_window(&self, shell_url: &str, bounds: Option<WindowBounds>) -> ViewId;
    /// Creates a tab view in window `opts.window`, loading `opts.url`.
    fn create_view(&self, opts: ViewOptions) -> ViewId;
    /// Moves tab `view` into `window` as it is: no reload (D140, S9). It keeps its bounds and
    /// whether it shows until told otherwise. A window left with no tab closes.
    fn move_view(&self, view: ViewId, window: ViewId);
    /// Brings `window` to the front, with the keyboard.
    fn activate_window(&self, window: ViewId);
    /// The window (its shell's view) seen at screen point (`x`, `y`), in DIP: the topmost window
    /// there is one of ours. `None` over another program's window or the desktop (D143).
    fn window_at(&self, x: i32, y: i32) -> Option<ViewId>;
    /// Closes a tab view. [`EngineEvent::ViewClosed`] follows, unless the page cancels the close
    /// (`beforeunload`).
    fn close_view(&self, view: ViewId);
    fn set_bounds(&self, view: ViewId, rect: Rect);
    fn set_visible(&self, view: ViewId, visible: bool);
    /// Whether `window` can be seen: false while it is minimized or covered whole, or the
    /// display is off (what its shell's own `document.visibilityState` says). While it cannot,
    /// every tab in it is hidden, so no page draws.
    fn set_window_shown(&self, window: ViewId, shown: bool);
    /// Gives keyboard focus to a view: a shell or a tab. In a window that is not active, the
    /// view takes the keyboard once its window is active again; the window is not activated.
    fn focus(&self, view: ViewId);
    /// Loads `url` in a tab.
    fn navigate(&self, view: ViewId, url: &str);
    fn nav(&self, view: ViewId, nav: Nav);
    /// Runs `js` in the main frame of `view`'s current page. Lost if the page has not loaded.
    fn run_script(&self, view: ViewId, js: &str);
    /// Sends `message` to the page agent of `view`'s main frame, as if it answered one of its
    /// messages: for an answer that comes later (a translation, D177). Lost if the frame has no
    /// agent (not an `http` or `https` page, or not loaded yet).
    fn tell_agent(&self, view: ViewId, message: &str);
    fn page_command(&self, view: ViewId, command: PageCommand);
    /// Acts on `window` as its title bar's button would (D160).
    fn window_button(&self, window: ViewId, button: WindowButton);
    /// Puts `window` in full screen (the whole screen, no frame) or back as it was before.
    fn set_fullscreen(&self, window: ViewId, fullscreen: bool);
    /// Closes every window, as when the user closes the last one: their tabs close
    /// `with_window` and the engine stops.
    fn close_window(&self);
    /// Ends the full screen that `view`'s page asked for. [`EngineEvent::FullscreenChanged`]
    /// follows.
    fn exit_page_fullscreen(&self, view: ViewId);
    /// Acts on download `id`; nothing happens if the engine has no such download or the
    /// action does not fit its state (cancelling a finished one).
    fn download_action(&self, id: u32, action: DownloadAction);
    /// Opens the downloaded file `path` with its usual program, or (`reveal`) its folder with
    /// it selected. Never done without the user asking; nothing if `path` is not a file
    /// (`reveal` then opens the folder it was in).
    fn open_download(&self, path: &std::path::Path, reveal: bool);
    /// Downloads `url` as tab `view` would (its persona's cookies), as a link with `download`
    /// does: a retry. [`EngineEvent::Download`] follows with a new id. Nothing if `view` is gone.
    fn start_download(&self, view: ViewId, url: &str);
    /// Chromium's Secure DNS: upgrade lookups to DNS-over-HTTPS when the resolver the system
    /// uses offers it, or not. The engine remembers it.
    fn set_secure_dns(&self, on: bool);
    /// Mouse gestures (D174): what the engine watches the mouse in tabs for, from now on.
    /// [`EngineEvent::Gesture`] follows each one made; a stroke closes the context menu its
    /// right button would open.
    fn set_gestures(&self, setup: gesture::GestureSetup);
    /// The sites whose background tabs are never frozen (D42): registrable domains, each with
    /// its subdomains. Replaces the list before; the engine remembers it for every jar.
    fn set_keep_running(&self, sites: &[String]);
    /// What the app's page script must know in every frame at once (where Shield is paused),
    /// with each tab's [`ViewOptions::page_rules`]: sent to every frame of every tab, and given
    /// to the tabs created from now on. The page script reads it from the next document on.
    fn set_page_state(&self, state: &str);
    /// Answers question `id` of [`EngineEvent::PermissionAsked`].
    fn answer_permission(&self, id: u64, answer: Answer);
    /// Puts `cookies` into `persona`'s jar, opening it if no tab has yet (an import, D156);
    /// a cookie the jar refuses is left out. Never a burner's.
    fn set_cookies(&self, persona: &str, cookies: Vec<Cookie>);
    /// Downloads `url` for the app itself (filter lists, packs), through the engine's network
    /// with no cookies and no tab: not seen by [`EngineDelegate::on_request`].
    /// [`EngineEvent::Fetched`] follows with the returned id. Every caller is a row in
    /// ARCHITECTURE §12.
    fn fetch(&self, url: &str) -> u64;
    /// Like [`fetch`](Self::fetch), for what is too big to hold in memory (the AI's installer):
    /// the body goes into the file `path`, created or replaced. [`EngineEvent::FetchProgress`]
    /// follows as it arrives, then [`EngineEvent::FetchedToFile`]; a file that did not arrive
    /// whole is removed. Every caller is a row in ARCHITECTURE §12.
    fn fetch_to_file(&self, url: &str, path: &std::path::Path) -> u64;
    /// A [`Requester`] for this engine's network.
    fn requester(&self) -> Requester;
    /// A [`Waker`] for this engine's UI thread.
    fn waker(&self) -> Waker;
    /// Reads the document in `view`'s main frame as it is now (the live DOM, scripts' changes
    /// included), as HTML. [`EngineEvent::PageSource`] follows with the returned id.
    fn page_source(&self, view: ViewId) -> u64;
    /// Sends a DevTools protocol command, `method` with `params` (a JSON object), to `view`'s
    /// page, which reaches the tab's own persona (its storage, cookies and cache).
    /// [`EngineEvent::DevTools`] follows with the returned id. For what the engine has no method
    /// of its own for: clearing and measuring a site's storage (Scrub, S8).
    fn devtools(&self, view: ViewId, method: &str, params: &str) -> u64;
    /// A list over the tabs of `window`, such as the address bar's (D16): an owned frameless
    /// window that never takes the keyboard or activation, showing `url` from the shell
    /// (`renegade://shell/…`, with the shell's rights). Hidden at first; placed with
    /// [`set_bounds`](Self::set_bounds) (DIP, relative to the shell) and shown with
    /// [`set_visible`](Self::set_visible), like a tab; [`run_script`](Self::run_script) reaches its
    /// page. One a window; it closes with its window.
    fn create_popup(&self, window: ViewId, url: &str) -> ViewId;
    /// A panel over the tabs of `window`, under the shell button that opened it (D146): like
    /// [`create_popup`](Self::create_popup), but it takes the keyboard. Shown with
    /// [`set_visible`](Self::set_visible), it is activated and its page focused; hidden, its
    /// window is activated again, where focus goes back to what had it. Its page hears the
    /// keyboard leave (`blur`) when anything else is clicked. One a window; it closes with its
    /// window.
    fn create_panel(&self, window: ViewId, url: &str) -> ViewId;
    /// An extension's popup (docs/specs/extensions.md, UI): `url`, a page of the extension, in
    /// an owned frameless window over the tabs, on `persona`'s jar, as the extension's page with
    /// none of the shell's rights. It takes the keyboard, sizes itself to the page (as Chrome's:
    /// at most 800×600 DIP) with its top-right corner at `anchor`'s bottom-right (the button, DIP
    /// relative to the shell), and closes when Renegade's window is active again, or by itself
    /// (`window.close()`). It never leaves its extension's pages: a link it opens elsewhere
    /// arrives as [`EngineEvent::ExtensionTab`]. One at a time: a new one closes the last.
    /// Nothing happens for a persona with no jar yet, or a burner's. Over `window`.
    fn open_extension_popup(&self, window: ViewId, persona: &str, url: &str, anchor: Rect);
    /// Evaluates `expression` in the service worker of extension `extension` (its id) in the
    /// context of `view`'s page, over the tab's DevTools (S5), awaiting a promise. Its value as
    /// JSON comes back as [`EngineEvent::DevTools`] with the id returned. A stopped worker is
    /// started first (D116); an error if it does not start.
    fn extension_worker(&self, view: ViewId, extension: &str, expression: &str) -> u64;
}

/// Callbacks the engine makes into the app, on its UI thread. They must be fast.
///
/// The engine never calls these from inside one of its own [`Engine`] methods, so an
/// implementation may hold its own lock while it calls the engine.
pub trait EngineDelegate: Send + Sync {
    /// A key went down in `view`. Return true if it is an app shortcut; the page then never
    /// sees it.
    fn on_key(&self, view: ViewId, key: Key) -> bool;
    /// Answers a `renegade://` request (see [`PageRequest`] for which ones arrive).
    fn on_page_request(&self, request: PageRequest) -> PageResponse;
    fn on_event(&self, event: EngineEvent);
    /// Pipeline station 2 (ARCHITECTURE §8): what to do with a request before it is sent.
    /// Unlike the others, called on the engine's **IO thread**, for every `http` and `https`
    /// request a tab or one of its workers makes: answer in microseconds, never wait for the UI
    /// thread. A tab's requests come back with their verdicts as [`EngineEvent::Requests`].
    /// Also asked on the UI thread about a link the user copies, as a page: a
    /// [`Verdict::Rewrite`] with an address is what goes on the clipboard instead.
    fn on_request(&self, request: &Request) -> Verdict;
    /// Pipeline station 6: `message` from the page agent, the script the app gave the engine at
    /// start, which runs in every `http` and `https` frame of a tab before the page's own
    /// scripts. The answer, if any, goes back to the agent in that frame. The agent shares its
    /// world with the page's scripts: what it says is page content, never trusted (rule 9).
    fn on_agent_message(&self, view: ViewId, frame: &Frame, message: &str) -> Option<String>;
    /// Pipeline station 5: the whole body of a response to `request`, which the app asked to
    /// filter ([`Rewrite::filter_body`]), decoded (S2). Return what the page gets instead, or
    /// `None` to leave it. On the engine's **IO thread**, once the response is complete; the
    /// page waits for it. A tab's changes come back as [`EngineEvent::BodyFiltered`].
    fn on_response_body(&self, request: &Request, body: &[u8]) -> Option<Filtered>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineEvent {
    /// The engine has started. The app may open its window.
    Ready,
    /// A page in `view` asks the user something only the app answers
    /// ([`Engine::answer_permission`] with `id`); `origin` asks.
    PermissionAsked {
        view: ViewId,
        id: u64,
        origin: String,
        asked: Asked,
    },
    /// Question `id` went without an answer: its page went away.
    PermissionGone { view: ViewId, id: u64 },
    /// Tab `view`'s page is about to go to `url`: a navigation the page or the user started, or
    /// a step of a server's redirect (`redirect`). `gesture`: the page's user started it (a
    /// click). For bounce tracking.
    Browsing {
        view: ViewId,
        url: String,
        redirect: bool,
        gesture: bool,
    },
    /// A page in `opener` asked for `url` in a new tab or window: a link target, `window.open`,
    /// a middle click, "open link in new tab". The engine has not opened it.
    OpenRequested {
        opener: ViewId,
        url: String,
        background: bool,
    },
    /// An extension opened `url` in a tab of its own (`chrome.tabs.create`, its options page)
    /// in `persona`. Chrome put it in a window of Chrome's, which the engine has closed; the app
    /// opens it as a tab (O16).
    ExtensionTab { persona: String, url: String },
    /// Renegade was started again with this profile while it runs: by Windows for a link or file
    /// another program opens (D166), or from the Start menu. `args` are that command line's
    /// arguments that are not switches, untrusted; `cwd` its folder, for relative paths.
    Relaunched { args: Vec<String>, cwd: String },
    /// A link in `opener` was clicked with Shift (Chromium's "new window"): the app shows it in
    /// a peek over the tab (docs/specs/tabs-and-omnibox.md, Peek). The engine has not opened it.
    PeekRequested { opener: ViewId, url: String },
    /// Keyboard focus is leaving `view`, past its last element (`forward`) or its first.
    FocusLeaving { view: ViewId, forward: bool },
    /// A tab view has closed: on its own, or because the last window is closing (`with_window`:
    /// Renegade quits). A window that is not the last closes its tabs one by one, as if each was
    /// closed by hand. When a window's last tab closes, the window closes with it.
    ViewClosed { view: ViewId, with_window: bool },
    /// A window moved, changed size, or was maximized or restored. Not sent while minimized.
    WindowChanged {
        window: ViewId,
        bounds: WindowBounds,
    },
    /// A window that is not the last begins to close: its tabs close next, one by one, then
    /// [`EngineEvent::WindowClosed`] follows, unless a page cancels the close (D167).
    WindowClosing(ViewId),
    /// A window has closed, with its shell and list.
    WindowClosed(ViewId),
    /// A view's page title changed.
    TitleChanged { view: ViewId, title: String },
    /// A view's page icon, as PNG (D159): fetched by the view itself, in its own context.
    FaviconChanged { view: ViewId, png: Vec<u8> },
    /// A view's main frame now shows `url`.
    AddressChanged { view: ViewId, url: String },
    /// A view started or stopped loading; what its history allows now.
    LoadingChanged {
        view: ViewId,
        loading: bool,
        can_go_back: bool,
        can_go_forward: bool,
    },
    /// Keyboard focus moved to a view, or out of the window (`None`).
    FocusChanged(Option<ViewId>),
    /// A tab's zoom changed, by a command, the mouse wheel, or a page of another site.
    ZoomChanged { view: ViewId, percent: u32 },
    /// A mouse gesture made in tab `view` (D174): real input only, never a page's events.
    Gesture {
        view: ViewId,
        gesture: gesture::Gesture,
    },
    /// A tab's page entered or left full screen (a video's full-screen button). The engine
    /// has made the page fill the tab; the app decides what the window does.
    FullscreenChanged { view: ViewId, fullscreen: bool },
    /// A download started or changed.
    Download(Download),
    /// A tab's main frame committed a new document (not a same-page navigation): what was done
    /// to the page before is over.
    PageStarted { view: ViewId },
    /// Requests a tab made, in order, with the verdict each got from
    /// [`EngineDelegate::on_request`]. Reported together, at most ten times a second, so that a
    /// page retrying a request in a loop cannot flood the app.
    Requests {
        view: ViewId,
        requests: Vec<(Request, Verdict)>,
    },
    /// The app changed the body of a response to `request`, of a tab
    /// ([`EngineDelegate::on_response_body`]): what it took out, for the page ledger. A page's
    /// own document may come before or after its [`EngineEvent::PageStarted`].
    BodyFiltered {
        view: ViewId,
        request: Request,
        ledger: Vec<(String, u32)>,
    },
    /// A request of a tab the app measures ([`Rewrite::measure`]) came back whole: the response's
    /// type (`image/gif`) and the bytes received.
    Loaded {
        view: ViewId,
        request: Request,
        mime: String,
        bytes: i64,
    },
    /// A [`Engine::fetch`] ended: the body of a 200 response, or why there is none.
    Fetched {
        id: u64,
        result: Result<Vec<u8>, String>,
    },
    /// How much of a [`Engine::fetch_to_file`] has arrived, about every megabyte, and its size
    /// when the server gave one.
    FetchProgress {
        id: u64,
        received: u64,
        total: Option<u64>,
    },
    /// A [`Engine::fetch_to_file`] ended: the file's size once whole, or why it is not there.
    FetchedToFile {
        id: u64,
        result: Result<u64, String>,
    },
    /// A [`Waker`] was called: something done on another thread is ready to look at.
    Woken,
    /// A [`Engine::page_source`] ended: the page's HTML, or `None` if the view had no page.
    PageSource { id: u64, html: Option<String> },
    /// A [`Engine::devtools`] command was answered: its `result` as JSON, or the error.
    DevTools {
        id: u64,
        result: Result<String, String>,
    },
}

#[cfg(test)]
mod tests {

    fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    /// Two monitors: the primary 1920x1080 with a 40 DIP taskbar, and one at 150 % to its
    /// right, 2560x1440 pixels = 1707x960 DIP.
    fn two_screens() -> [Screen; 2] {
        let primary = rect(0, 0, 1920, 1080);
        let right = rect(1920, 0, 1707, 960);
        [
            Screen {
                bounds: primary,
                work: rect(0, 0, 1920, 1040),
            },
            Screen {
                bounds: right,
                work: right,
            },
        ]
    }

    fn at(x: i32, y: i32, width: i32, height: i32, screen: Option<Rect>) -> WindowBounds {
        WindowBounds {
            x,
            y,
            width,
            height,
            maximized: false,
            screen,
        }
    }

    #[test]
    fn a_window_on_a_monitor_still_there_comes_back_where_it_was() {
        let screens = two_screens();
        let saved = at(2000, 100, 1200, 800, Some(screens[1].bounds));
        assert_eq!(place_window(saved, &screens), saved);
        // Not known which monitor (saved before D165): the one it is on.
        let old = at(100, 100, 1200, 800, None);
        assert_eq!(place_window(old, &screens).screen, Some(screens[0].bounds));
        assert_eq!(place_window(old, &screens).x, 100);
    }

    #[test]
    fn a_window_whose_monitor_went_comes_back_on_the_primary_whole() {
        let screens = two_screens();
        // It was on a third monitor, left of the primary, now unplugged.
        let gone = rect(-2560, 0, 2560, 1440);
        let saved = at(-2400, 50, 2200, 1300, Some(gone));
        let placed = place_window(saved, &screens[..1]);
        assert_eq!(placed, at(0, 0, 1920, 1040, Some(screens[0].bounds)));
        // Off every screen, by a damaged save: inside the primary's work area.
        let lost = at(9000, -9000, 800, 600, None);
        assert_eq!(
            place_window(lost, &screens),
            at(1120, 0, 800, 600, Some(screens[0].bounds))
        );
    }

    #[test]
    fn a_monitor_that_changed_scale_keeps_the_window_inside_it() {
        let screens = two_screens();
        // Saved on the right monitor at 100 % (2560x1440 DIP); it is at 150 % now.
        let before = rect(1920, 0, 2560, 1440);
        let saved = at(2400, 200, 1800, 1100, Some(before));
        let placed = place_window(saved, &screens);
        assert_eq!(placed, at(1920, 0, 1707, 960, Some(screens[1].bounds)));
    }

    #[test]
    fn a_maximized_window_maximizes_on_its_own_monitor() {
        let screens = two_screens();
        // Moved, maximized, to the right monitor (Win+Shift+Right): its restored rectangle is
        // still on the primary.
        let saved = WindowBounds {
            maximized: true,
            ..at(100, 100, 1000, 700, Some(screens[1].bounds))
        };
        let placed = place_window(saved, &screens);
        assert!(placed.maximized);
        assert_eq!((placed.x, placed.y, placed.width), (1920, 100, 1000));
        // No monitor known at all: as saved.
        assert_eq!(place_window(saved, &[]), saved);
    }
    use super::*;

    #[test]
    fn zoom_levels_read_as_percentages() {
        assert_eq!(zoom_percent(0.0), 100);
        assert_eq!(zoom_percent(1.0), 120);
        assert_eq!(zoom_percent(-1.0), 83);
        // Chrome's 110 % and 90 % steps.
        assert_eq!(zoom_percent(1.1_f64.ln() / 1.2_f64.ln()), 110);
        assert_eq!(zoom_percent(0.9_f64.ln() / 1.2_f64.ln()), 90);
    }
}
