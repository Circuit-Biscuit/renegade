use crate::{
    DownloadAction, Engine, EngineDelegate, EngineEvent, Nav, PageCommand, Rect, ViewId,
    ViewOptions, WindowBounds, WindowButton,
};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

/// One command the app sent to a [`FakeEngine`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    OpenWindow {
        shell_url: String,
        bounds: Option<WindowBounds>,
        view: ViewId,
    },
    CreateView {
        view: ViewId,
        opts: ViewOptions,
    },
    CloseView(ViewId),
    /// A tab moved into a window: (tab, window).
    MoveView(ViewId, ViewId),
    ActivateWindow(ViewId),
    SetBounds(ViewId, Rect),
    SetVisible(ViewId, bool),
    /// (window, shown).
    WindowShown(ViewId, bool),
    CloseWindow,
    Focus(ViewId),
    Navigate(ViewId, String),
    Nav(ViewId, Nav),
    RunScript(ViewId, String),
    TellAgent(ViewId, String),
    PageCommand(ViewId, PageCommand),
    /// (window, full screen).
    SetFullscreen(ViewId, bool),
    WindowButton(ViewId, WindowButton),
    ExitPageFullscreen(ViewId),
    DownloadAction(u32, DownloadAction),
    StartDownload(ViewId, String),
    OpenDownload(std::path::PathBuf, bool),
    SetSecureDns(bool),
    SetGestures(crate::gesture::GestureSetup),
    KeepRunning(Vec<String>),
    PageState(String),
    AnswerPermission(u64, crate::Answer),
    /// (persona, how many cookies): never their values.
    SetCookies(String, usize),
    Fetch {
        id: u64,
        url: String,
    },
    FetchToFile {
        id: u64,
        url: String,
        path: std::path::PathBuf,
    },
    PageSource {
        id: u64,
        view: ViewId,
    },
    DevTools {
        id: u64,
        view: ViewId,
        method: String,
        params: String,
    },
    CreatePopup {
        window: ViewId,
        view: ViewId,
        url: String,
    },
    CreatePanel {
        window: ViewId,
        view: ViewId,
        url: String,
    },
    ExtensionPopup {
        window: ViewId,
        persona: String,
        url: String,
        anchor: Rect,
    },
    ExtensionWorker {
        id: u64,
        view: ViewId,
        extension: String,
        expression: String,
    },
}

/// An [`Engine`] for tests. It records every call, hands out ids 1, 2, 3… in order (views,
/// fetches and page sources share them), and replays scripted events to a delegate. Clones
/// share the same record and script, so a test can keep one clone and give the other to the
/// code under test.
#[derive(Clone, Default)]
pub struct FakeEngine(Arc<Inner>);

#[derive(Default)]
struct Inner {
    calls: Mutex<Vec<Call>>,
    script: Mutex<VecDeque<EngineEvent>>,
    last_id: Mutex<u64>,
    window_at: Mutex<Option<ViewId>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl FakeEngine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Queues events for [`replay`](Self::replay).
    pub fn script(&self, events: impl IntoIterator<Item = EngineEvent>) {
        lock(&self.0.script).extend(events);
    }

    /// Delivers the queued events to `delegate` in order, including events queued while it
    /// runs. The delegate may call this engine meanwhile. Returns how many were delivered.
    pub fn replay(&self, delegate: &dyn EngineDelegate) -> usize {
        let mut delivered = 0;
        loop {
            // Its own statement: in a `while let` the guard would live through the body, and a
            // delegate that scripts more events would deadlock.
            let next = lock(&self.0.script).pop_front();
            let Some(event) = next else {
                return delivered;
            };
            delegate.on_event(event);
            delivered += 1;
        }
    }

    /// What [`Engine::window_at`] answers from now on, wherever it is asked.
    pub fn set_window_at(&self, window: Option<ViewId>) {
        *lock(&self.0.window_at) = window;
    }

    /// The calls made since the last time this was asked.
    pub fn take_calls(&self) -> Vec<Call> {
        std::mem::take(&mut *lock(&self.0.calls))
    }

    fn record(&self, call: Call) {
        lock(&self.0.calls).push(call);
    }

    fn next_id(&self) -> ViewId {
        let mut last = lock(&self.0.last_id);
        *last += 1;
        ViewId(*last)
    }
}

impl Engine for FakeEngine {
    fn open_window(&self, shell_url: &str, bounds: Option<WindowBounds>) -> ViewId {
        let view = self.next_id();
        self.record(Call::OpenWindow {
            shell_url: shell_url.to_owned(),
            bounds,
            view,
        });
        view
    }

    fn create_view(&self, opts: ViewOptions) -> ViewId {
        let view = self.next_id();
        self.record(Call::CreateView { view, opts });
        view
    }

    fn close_view(&self, view: ViewId) {
        self.record(Call::CloseView(view));
    }

    fn move_view(&self, view: ViewId, window: ViewId) {
        self.record(Call::MoveView(view, window));
    }

    fn activate_window(&self, window: ViewId) {
        self.record(Call::ActivateWindow(window));
    }

    fn window_at(&self, _x: i32, _y: i32) -> Option<ViewId> {
        *lock(&self.0.window_at)
    }

    fn set_bounds(&self, view: ViewId, rect: Rect) {
        self.record(Call::SetBounds(view, rect));
    }

    fn set_visible(&self, view: ViewId, visible: bool) {
        self.record(Call::SetVisible(view, visible));
    }

    fn set_window_shown(&self, window: ViewId, shown: bool) {
        self.record(Call::WindowShown(window, shown));
    }

    fn focus(&self, view: ViewId) {
        self.record(Call::Focus(view));
    }

    fn navigate(&self, view: ViewId, url: &str) {
        self.record(Call::Navigate(view, url.to_owned()));
    }

    fn nav(&self, view: ViewId, nav: Nav) {
        self.record(Call::Nav(view, nav));
    }

    fn run_script(&self, view: ViewId, js: &str) {
        self.record(Call::RunScript(view, js.to_owned()));
    }

    fn tell_agent(&self, view: ViewId, message: &str) {
        self.record(Call::TellAgent(view, message.to_owned()));
    }

    fn page_command(&self, view: ViewId, command: PageCommand) {
        self.record(Call::PageCommand(view, command));
    }

    fn set_fullscreen(&self, window: ViewId, fullscreen: bool) {
        self.record(Call::SetFullscreen(window, fullscreen));
    }

    fn window_button(&self, window: ViewId, button: WindowButton) {
        self.record(Call::WindowButton(window, button));
    }

    fn close_window(&self) {
        self.record(Call::CloseWindow);
    }

    fn exit_page_fullscreen(&self, view: ViewId) {
        self.record(Call::ExitPageFullscreen(view));
    }

    fn download_action(&self, id: u32, action: DownloadAction) {
        self.record(Call::DownloadAction(id, action));
    }

    fn open_download(&self, path: &std::path::Path, reveal: bool) {
        self.record(Call::OpenDownload(path.into(), reveal));
    }

    fn start_download(&self, view: ViewId, url: &str) {
        self.record(Call::StartDownload(view, url.into()));
    }

    fn set_secure_dns(&self, on: bool) {
        self.record(Call::SetSecureDns(on));
    }

    fn set_gestures(&self, setup: crate::gesture::GestureSetup) {
        self.record(Call::SetGestures(setup));
    }

    fn set_keep_running(&self, sites: &[String]) {
        self.record(Call::KeepRunning(sites.to_vec()));
    }

    fn set_page_state(&self, state: &str) {
        self.record(Call::PageState(state.to_owned()));
    }

    fn set_cookies(&self, persona: &str, cookies: Vec<crate::Cookie>) {
        self.record(Call::SetCookies(persona.to_owned(), cookies.len()));
    }

    fn answer_permission(&self, id: u64, answer: crate::Answer) {
        self.record(Call::AnswerPermission(id, answer));
    }

    fn fetch(&self, url: &str) -> u64 {
        let id = self.next_id().0;
        self.record(Call::Fetch {
            id,
            url: url.to_owned(),
        });
        id
    }

    fn fetch_to_file(&self, url: &str, path: &std::path::Path) -> u64 {
        let id = self.next_id().0;
        self.record(Call::FetchToFile {
            id,
            url: url.to_owned(),
            path: path.to_owned(),
        });
        id
    }

    /// Answers nothing: tests of what goes over it give the provider a requester of their own.
    fn requester(&self) -> crate::Requester {
        Arc::new(|_| Err("FakeEngine has no network".into()))
    }

    /// Wakes nothing: tests call the app's handler of [`EngineEvent::Woken`] themselves.
    fn waker(&self) -> crate::Waker {
        Arc::new(|| {})
    }

    fn page_source(&self, view: ViewId) -> u64 {
        let id = self.next_id().0;
        self.record(Call::PageSource { id, view });
        id
    }

    fn devtools(&self, view: ViewId, method: &str, params: &str) -> u64 {
        let id = self.next_id().0;
        self.record(Call::DevTools {
            id,
            view,
            method: method.to_owned(),
            params: params.to_owned(),
        });
        id
    }

    fn create_popup(&self, window: ViewId, url: &str) -> ViewId {
        let view = self.next_id();
        self.record(Call::CreatePopup {
            window,
            view,
            url: url.to_owned(),
        });
        view
    }

    fn create_panel(&self, window: ViewId, url: &str) -> ViewId {
        let view = self.next_id();
        self.record(Call::CreatePanel {
            window,
            view,
            url: url.to_owned(),
        });
        view
    }

    fn open_extension_popup(&self, window: ViewId, persona: &str, url: &str, anchor: Rect) {
        self.record(Call::ExtensionPopup {
            window,
            persona: persona.to_owned(),
            url: url.to_owned(),
            anchor,
        });
    }

    fn extension_worker(&self, view: ViewId, extension: &str, expression: &str) -> u64 {
        let id = self.next_id().0;
        self.record(Call::ExtensionWorker {
            id,
            view,
            extension: extension.to_owned(),
            expression: expression.to_owned(),
        });
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Key, PageRequest, PageResponse};

    #[test]
    fn records_calls_in_order_with_fresh_ids() {
        let fake = FakeEngine::new();
        let shell = fake.open_window("shell", None);
        let tab = fake.create_view(ViewOptions {
            url: "a".into(),
            ..Default::default()
        });
        fake.focus(tab);
        assert_eq!((shell, tab), (ViewId(1), ViewId(2)));
        assert_eq!(
            fake.take_calls(),
            vec![
                Call::OpenWindow {
                    shell_url: "shell".into(),
                    bounds: None,
                    view: shell
                },
                Call::CreateView {
                    view: tab,
                    opts: ViewOptions {
                        url: "a".into(),
                        ..Default::default()
                    }
                },
                Call::Focus(tab),
            ]
        );
        assert!(fake.take_calls().is_empty());
    }

    /// Closes every view it hears about, and scripts one more event while replaying.
    struct Closer(FakeEngine);

    impl EngineDelegate for Closer {
        fn on_key(&self, _view: ViewId, _key: Key) -> bool {
            false
        }

        fn on_page_request(&self, _request: PageRequest) -> PageResponse {
            PageResponse::default()
        }

        fn on_request(&self, _request: &crate::Request) -> crate::Verdict {
            crate::Verdict::Allow
        }

        fn on_agent_message(
            &self,
            _view: ViewId,
            _frame: &crate::Frame,
            _message: &str,
        ) -> Option<String> {
            None
        }

        fn on_response_body(
            &self,
            _request: &crate::Request,
            _body: &[u8],
        ) -> Option<crate::Filtered> {
            None
        }

        fn on_event(&self, event: EngineEvent) {
            if let EngineEvent::ViewClosed { view, .. } = event {
                self.0.close_view(view);
                if view == ViewId(1) {
                    self.0.script([EngineEvent::ViewClosed {
                        view: ViewId(9),
                        with_window: false,
                    }]);
                }
            }
        }
    }

    #[test]
    fn replays_in_order_and_lets_the_delegate_call_back() {
        let fake = FakeEngine::new();
        fake.script([
            EngineEvent::ViewClosed {
                view: ViewId(1),
                with_window: false,
            },
            EngineEvent::Ready,
            EngineEvent::ViewClosed {
                view: ViewId(2),
                with_window: false,
            },
        ]);
        assert_eq!(fake.replay(&Closer(fake.clone())), 4);
        assert_eq!(
            fake.take_calls(),
            vec![
                Call::CloseView(ViewId(1)),
                Call::CloseView(ViewId(2)),
                Call::CloseView(ViewId(9)),
            ]
        );
        assert_eq!(fake.replay(&Closer(fake.clone())), 0);
    }
}
