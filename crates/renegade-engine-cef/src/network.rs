//! The tabs' requests as the app sees them (pipeline station 2, ARCHITECTURE §8), downloads
//! the app makes for itself ([`renegade_engine::Engine::fetch`]), and a page's HTML
//! ([`renegade_engine::Engine::page_source`]).

use super::{DELEGATE, cs, emit, lock, next_id, post, post_delayed, tab_browser, with};
use cef::*;
use renegade_engine::{
    AppAnswer, AppRequest, EngineEvent, Filtered, ResourceKind, Rewrite, StandIn, Verdict, ViewId,
};
use std::{
    collections::HashMap,
    fs::File,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
};

/// The tabs' browsers by CEF identifier, with what each carries for its persona's identity, for
/// the IO thread: the engine's state lives on the UI thread.
static TAB_VIEWS: LazyLock<Mutex<HashMap<i32, (ViewId, String)>>> = LazyLock::new(Default::default);

pub(crate) fn tab_created(browser: &Browser, view: ViewId, identity: String) {
    lock(&TAB_VIEWS).insert(browser.identifier(), (view, identity));
}

pub(crate) fn tab_closed(view: ViewId) {
    lock(&TAB_VIEWS).retain(|_, (v, _)| *v != view);
}

fn text(s: &CefStringUserfree) -> String {
    CefString::from(s).to_string()
}

/// Station 2 for a request of a tab or of one of its workers, on the IO thread (it hangs on the
/// tabs' request context, because workers' requests never reach a tab's handler: S4). Asks the
/// app, and returns a handler only for a request it blocks or answers with a stand-in: asking
/// costs microseconds, while a handler adds about 0.2 ms to its request (S2).
pub(crate) fn resource_request_handler(
    browser: Option<&mut Browser>,
    frame: Option<&mut Frame>,
    request: Option<&mut Request>,
    request_initiator: Option<&CefString>,
) -> Option<ResourceRequestHandler> {
    let request = request?;
    let delegate = DELEGATE.get()?;
    let url = text(&request.url());
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return None;
    }
    let (view, identity) = browser
        .as_ref()
        .and_then(|b| lock(&TAB_VIEWS).get(&b.identifier()).cloned())
        .unzip();
    let page = browser
        .and_then(|b| b.main_frame())
        .map(|f| text(&f.url()))
        .unwrap_or_default();
    // The initiator is the origin that asked; a frame's own URL when there is none (or an
    // opaque one, "null").
    let source = request_initiator
        .map(CefString::to_string)
        .filter(|s| !s.is_empty() && s != "null")
        .or_else(|| frame.map(|f| text(&f.url())))
        .unwrap_or_default();
    let asked = renegade_engine::Request {
        view,
        url,
        method: text(&request.method()),
        source,
        page,
        kind: kind(request.resource_type()),
        identity: identity.unwrap_or_default(),
        referrer: leaking_referrer(request),
    };
    let verdict = delegate.on_request(&asked);
    let handler = match &verdict {
        Verdict::Allow => None,
        Verdict::Block => Some(Refuse::new()),
        Verdict::Redirect(stand_in) => Some(Answer::new(stand_in.clone())),
        Verdict::Rewrite(rewrite) => Some(Change::new(rewrite.clone(), asked.clone())),
    };
    if let Some(view) = view {
        report(view, asked, verdict);
    }
    handler
}

/// The request's referrer where the page's policy sends it whole to other origins (found in M2:
/// CEF reports the page's full address and its policy, and Chromium cuts the address down to
/// what the policy allows only as the request leaves); empty under any other policy.
fn leaking_referrer(request: &Request) -> String {
    let policy = request.referrer_policy();
    let whole = policy == ReferrerPolicy::NEVER_CLEAR_REFERRER // `unsafe-url`
        || policy == ReferrerPolicy::CLEAR_REFERRER_ON_TRANSITION_FROM_SECURE_TO_INSECURE; // `no-referrer-when-downgrade`
    match whole {
        true => text(&request.referrer_url()),
        false => String::new(),
    }
}

/// Requests not reported yet, and whether a report is on its way.
#[derive(Default)]
struct Unreported {
    requests: Vec<(ViewId, renegade_engine::Request, Verdict)>,
    posted: bool,
}

static UNREPORTED: LazyLock<Mutex<Unreported>> = LazyLock::new(Default::default);

/// Reports a tab's requests to the app at most ten times a second (found in M2: a news page
/// retried one blocked request about 160 times a second, one UI event and shell redraw each).
fn report(view: ViewId, request: renegade_engine::Request, verdict: Verdict) {
    let mut unreported = lock(&UNREPORTED);
    unreported.requests.push((view, request, verdict));
    if !unreported.posted {
        unreported.posted = true;
        post_delayed(ThreadId::UI, 100, || {
            let requests = {
                let mut unreported = lock(&UNREPORTED);
                unreported.posted = false;
                std::mem::take(&mut unreported.requests)
            };
            let mut by_tab: Vec<(ViewId, Vec<_>)> = Vec::new();
            for (view, request, verdict) in requests {
                match by_tab.iter_mut().find(|(v, _)| *v == view) {
                    Some((_, requests)) => requests.push((request, verdict)),
                    None => by_tab.push((view, vec![(request, verdict)])),
                }
            }
            for (view, requests) in by_tab {
                emit(EngineEvent::Requests { view, requests });
            }
        });
    }
}

fn kind(resource: ResourceType) -> ResourceKind {
    match resource {
        ResourceType::MAIN_FRAME | ResourceType::NAVIGATION_PRELOAD_MAIN_FRAME => {
            ResourceKind::MainFrame
        }
        ResourceType::SUB_FRAME | ResourceType::NAVIGATION_PRELOAD_SUB_FRAME => {
            ResourceKind::SubFrame
        }
        ResourceType::STYLESHEET => ResourceKind::Stylesheet,
        ResourceType::SCRIPT | ResourceType::WORKER | ResourceType::SERVICE_WORKER => {
            ResourceKind::Script
        }
        ResourceType::SHARED_WORKER => ResourceKind::SharedWorker,
        ResourceType::IMAGE | ResourceType::FAVICON => ResourceKind::Image,
        ResourceType::FONT_RESOURCE => ResourceKind::Font,
        ResourceType::MEDIA => ResourceKind::Media,
        ResourceType::XHR => ResourceKind::Xhr,
        ResourceType::PING => ResourceKind::Ping,
        ResourceType::OBJECT | ResourceType::PLUGIN_RESOURCE => ResourceKind::Object,
        _ => ResourceKind::Other,
    }
}

// Braces, not a unit struct (see ShellView in lib.rs).
wrap_resource_request_handler! {
    struct Refuse {}

    impl ResourceRequestHandler {
        // The request fails before it leaves: no DNS lookup, no connection (S2: `ERR_ABORTED`).
        fn on_before_resource_load(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            _callback: Option<&mut Callback>,
        ) -> ReturnValue {
            ReturnValue::CANCEL
        }
    }
}

wrap_resource_request_handler! {
    struct Answer {
        stand_in: StandIn,
    }

    impl ResourceRequestHandler {
        // Written out: the binding's default answer is `CANCEL`.
        fn on_before_resource_load(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            _callback: Option<&mut Callback>,
        ) -> ReturnValue {
            ReturnValue::CONTINUE
        }

        // The request is answered here and never leaves (S2: faster than the network).
        fn resource_handler(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
        ) -> Option<ResourceHandler> {
            Some(Serve::new(self.stand_in.clone(), Arc::default(), Arc::default()))
        }
    }
}

wrap_resource_request_handler! {
    struct Change {
        rewrite: Rewrite,
        // The request as the app was asked about it: for the body filter.
        asked: renegade_engine::Request,
    }

    impl ResourceRequestHandler {
        // A new address redirects the request there (S2: `Request::set_url`), so a page's own
        // address shows it; a new referrer keeps the page's policy for the rest.
        fn on_before_resource_load(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _callback: Option<&mut Callback>,
        ) -> ReturnValue {
            if let Some(request) = request {
                let rewrite = &self.rewrite;
                if let Some(url) = &rewrite.url {
                    request.set_url(Some(&cs(url)));
                }
                if let Some(referrer) = &rewrite.referrer {
                    request.set_referrer(Some(&cs(referrer)), request.referrer_policy());
                }
                if rewrite.gpc {
                    request.set_header_by_name(Some(&cs("Sec-GPC")), Some(&cs("1")), 1);
                }
            }
            // Written out: the binding's default answer is `CANCEL`.
            ReturnValue::CONTINUE
        }

        // A request with a handler gets its cookies from CEF, which ignores Chromium's own
        // blocking of third-party cookies (found in M2): refused here.
        fn cookie_access_filter(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
        ) -> Option<CookieAccessFilter> {
            (!self.rewrite.cookies).then(NoCookies::new)
        }

        fn resource_response_filter(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            _response: Option<&mut Response>,
        ) -> Option<ResponseFilter> {
            self.rewrite
                .filter_body
                .then(|| BodyFilter::new(Arc::default(), self.asked.clone()))
        }

        // A request the app measures: what came back, once it is complete.
        fn on_resource_load_complete(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            response: Option<&mut Response>,
            status: UrlrequestStatus,
            received_content_length: i64,
        ) {
            let Some(view) = self.asked.view.filter(|_| self.rewrite.measure) else {
                return;
            };
            if status != UrlrequestStatus::SUCCESS {
                return;
            }
            let mime = response.map(|r| text(&r.mime_type())).unwrap_or_default();
            let request = self.asked.clone();
            let bytes = received_content_length;
            post(move || emit(EngineEvent::Loaded { view, request, mime, bytes }));
        }
    }
}

/// The most of a body the filter holds for the app: a bigger one goes to the page as it is.
const BODY_MAX: usize = 16 << 20;

/// A body on its way through [`BodyFilter`].
#[derive(Default)]
struct Body {
    /// Held until the response is complete.
    held: Vec<u8>,
    /// What goes to the page, from `sent` on; once it exists, input passes straight into it.
    out: Option<Vec<u8>>,
    sent: usize,
}

// Station 5 (S2): holds the decoded body until the response is complete, gives it to the app,
// and writes out what the app returns, in pieces as large as CEF's buffer. A body larger than
// `BODY_MAX` stops being held: it goes on as it comes, unchanged.
wrap_response_filter! {
    struct BodyFilter {
        body: Arc<Mutex<Body>>,
        request: renegade_engine::Request,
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
            let input = data_in.map(|data| data.as_slice()).unwrap_or_default();
            *read = input.len();
            *written = 0;
            let mut body = lock(&self.body);
            let body = &mut *body;
            match &mut body.out {
                Some(pending) => pending.extend_from_slice(input),
                None if !input.is_empty() => {
                    body.held.extend_from_slice(input);
                    if body.held.len() <= BODY_MAX {
                        return ResponseFilterStatus::NEED_MORE_DATA;
                    }
                    body.out = Some(std::mem::take(&mut body.held));
                }
                None => {
                    let held = std::mem::take(&mut body.held);
                    let filtered = DELEGATE.get().and_then(|d| d.on_response_body(&self.request, &held));
                    body.out = Some(match filtered {
                        Some(Filtered { body, ledger }) => {
                            if let Some(view) = self.request.view.filter(|_| !ledger.is_empty()) {
                                let request = self.request.clone();
                                post(move || emit(EngineEvent::BodyFiltered { view, request, ledger }));
                            }
                            body
                        }
                        None => held,
                    });
                }
            }
            let Some(pending) = body.out.as_mut() else {
                return ResponseFilterStatus::ERROR;
            };
            let count = (pending.len() - body.sent).min(out.len());
            out[..count].copy_from_slice(&pending[body.sent..body.sent + count]);
            *written = count;
            body.sent += count;
            // What was sent is let go of now and then, not at every piece.
            if body.sent > 1 << 20 && body.sent * 2 > pending.len() {
                pending.drain(..body.sent);
                body.sent = 0;
            }
            match body.sent == pending.len() {
                true => ResponseFilterStatus::DONE,
                false => ResponseFilterStatus::NEED_MORE_DATA,
            }
        }
    }
}

// Braces, not a unit struct (see ShellView in lib.rs).
wrap_cookie_access_filter! {
    struct NoCookies {}

    impl CookieAccessFilter {
        fn can_send_cookie(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            _cookie: Option<&Cookie>,
        ) -> i32 {
            0
        }

        fn can_save_cookie(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            _response: Option<&mut Response>,
            _cookie: Option<&Cookie>,
        ) -> i32 {
            0
        }
    }
}

// `origin`: the Origin the request carried, if any; `sent`: how many bytes went out. (The macro
// takes no doc comments on fields.)
wrap_resource_handler! {
    struct Serve {
        stand_in: StandIn,
        origin: Arc<Mutex<Option<String>>>,
        sent: Arc<AtomicUsize>,
    }

    impl ResourceHandler {
        fn open(&self, request: Option<&mut Request>, handle_request: Option<&mut i32>, _callback: Option<&mut Callback>) -> i32 {
            let origin = request
                .map(|r| text(&r.header_by_name(Some(&cs("Origin")))))
                .filter(|o| !o.is_empty());
            *lock(&self.origin) = origin;
            if let Some(handle_request) = handle_request {
                *handle_request = 1;
            }
            1
        }

        fn response_headers(&self, response: Option<&mut Response>, response_length: Option<&mut i64>, _redirect_url: Option<&mut CefString>) {
            if let Some(response) = response {
                response.set_status(200);
                response.set_status_text(Some(&cs("OK")));
                response.set_mime_type(Some(&cs(&self.stand_in.mime)));
                // Readable from any page, as the real file would have been for the page that
                // asked; with credentials only by naming the origin.
                let header = |name: &str, value: &str| {
                    response.set_header_by_name(Some(&cs(name)), Some(&cs(value)), 1)
                };
                match lock(&self.origin).as_deref() {
                    Some(origin) => {
                        header("Access-Control-Allow-Origin", origin);
                        header("Access-Control-Allow-Credentials", "true");
                    }
                    None => header("Access-Control-Allow-Origin", "*"),
                }
                // Never cached: with Shield paused, the real file must load.
                header("Cache-Control", "no-store");
            }
            if let Some(response_length) = response_length {
                *response_length = i64::try_from(self.stand_in.body.len()).unwrap_or(i64::MAX);
            }
        }

        fn read(&self, data_out: *mut u8, bytes_to_read: i32, bytes_read: Option<&mut i32>, _callback: Option<&mut ResourceReadCallback>) -> i32 {
            let body = &self.stand_in.body;
            let sent = self.sent.load(Relaxed).min(body.len());
            let room = usize::try_from(bytes_to_read).unwrap_or(0) * usize::from(!data_out.is_null());
            let count = (body.len() - sent).min(room);
            if count > 0 {
                // SAFETY: CEF passes `bytes_to_read` writable bytes at `data_out`, valid during
                // this call, and `count` is no more than that.
                unsafe { std::ptr::copy_nonoverlapping(body[sent..].as_ptr(), data_out, count) };
                self.sent.store(sent + count, Relaxed);
            }
            if let Some(bytes_read) = bytes_read {
                *bytes_read = i32::try_from(count).unwrap_or(0);
            }
            // 0 once everything was sent: the response is complete.
            i32::from(count > 0)
        }
    }
}

/// Most bytes one fetch may bring. The biggest filter list is about 15 MB.
const FETCH_LIMIT: usize = 64 << 20;

/// Starts downloading `url` for the app; [`EngineEvent::Fetched`] follows with the id returned.
pub(crate) fn fetch(url: &str) -> u64 {
    let id = next_id().0;
    let url = url.to_owned();
    // Posted: never start a URL request from inside another CEF callback (S2).
    post(move || start(id, &url));
    id
}

fn start(id: u64, url: &str) {
    let client = Fetching::new(id, Arc::new(Mutex::new(Some(Vec::new()))));
    if let Err(why) = request(id, url, client) {
        emit(EngineEvent::Fetched {
            id,
            result: Err(why.to_owned()),
        })
    }
}

/// Starts the app's request `id` for `url`, answered to `client`.
fn request(id: u64, url: &str, client: UrlrequestClient) -> Result<(), &'static str> {
    let request = request_create().ok_or("could not create the request")?;
    request.set_url(Some(&cs(url)));
    send(id, request, client, 0)
}

/// Starts the app's request `id`, answered to `client`. `flags`: CEF's, beyond these: none
/// lets cookies or other credentials be sent or saved (`UR_FLAG_ALLOW_STORED_CREDENTIALS` is
/// never set).
fn send(
    id: u64,
    mut request: Request,
    mut client: UrlrequestClient,
    flags: i32,
) -> Result<(), &'static str> {
    request.set_flags(flags);
    // No request context: the global one, the shell's. No tab, so station 2 never sees it,
    // and none of the tabs' cookies.
    let running = urlrequest_create(Some(&mut request), Some(&mut client), None)
        .ok_or("could not start the request")?;
    // Kept until it ends.
    with(|s| s.fetches.insert(id, running));
    Ok(())
}

/// The longest [`ask`] waits: a long answer from a slow cloud model.
const ASK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);

type Asked = Arc<Mutex<Option<std::sync::mpsc::Sender<Result<AppAnswer, String>>>>>;

/// The engine's [`renegade_engine::Requester`]: starts `asked` on the UI thread, as
/// [`fetch`] does (the shell's context, no cookies), and waits for its answer, whatever its
/// status. Refused on the UI thread, which has to answer it.
pub(crate) fn ask(asked: AppRequest) -> Result<AppAnswer, String> {
    if currently_on(ThreadId::UI) != 0 {
        return Err("asked on the UI thread".into());
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let id = next_id().0;
    post(move || {
        let answer: Asked = Arc::new(Mutex::new(Some(tx)));
        let fail = |why: &str| {
            if let Some(tx) = lock(&answer).take() {
                let _ = tx.send(Err(why.to_owned()));
            }
        };
        let Some(request) = request_create() else {
            return fail("could not create the request");
        };
        request.set_url(Some(&cs(&asked.url)));
        request.set_method(Some(&cs(&asked.method)));
        for (name, value) in &asked.headers {
            request.set_header_by_name(Some(&cs(name)), Some(&cs(value)), 1);
        }
        if let Some(body) = &asked.body {
            let (Some(mut data), Some(mut element)) =
                (post_data_create(), post_data_element_create())
            else {
                return fail("could not attach the body");
            };
            // CEF copies the bytes.
            element.set_to_bytes(body.len(), body.as_ptr());
            data.add_element(Some(&mut element));
            request.set_post_data(Some(&mut data));
        }
        let client = Asking::new(
            id,
            Arc::clone(&answer),
            Arc::new(Mutex::new(Some(Vec::new()))),
        );
        // A redirect could carry the key in its headers to another host (D75, D79): the
        // request stops there, and the answer is an error.
        let stop = sys::cef_urlrequest_flags_t::UR_FLAG_STOP_ON_REDIRECT.0;
        if let Err(why) = send(id, request, client, stop) {
            fail(why);
        }
    });
    rx.recv_timeout(ASK_TIMEOUT)
        .unwrap_or_else(|_| Err("no answer in time".into()))
}

// `answer`: where the answer goes, once. `body`: the body so far; `None` once it grew past
// `FETCH_LIMIT`.
wrap_urlrequest_client! {
    struct Asking {
        id: u64,
        answer: Asked,
        body: Arc<Mutex<Option<Vec<u8>>>>,
    }

    impl UrlrequestClient {
        fn on_download_data(&self, _request: Option<&mut Urlrequest>, data: *const u8, data_length: usize) {
            if data.is_null() || data_length == 0 {
                return;
            }
            // SAFETY: CEF passes `data_length` readable bytes at `data`, valid during this call.
            let bytes = unsafe { std::slice::from_raw_parts(data, data_length) };
            let mut body = lock(&self.body);
            match body.as_mut() {
                Some(so_far) if so_far.len() + bytes.len() <= FETCH_LIMIT => {
                    so_far.extend_from_slice(bytes)
                }
                _ => *body = None,
            }
        }

        fn on_request_complete(&self, request: Option<&mut Urlrequest>) {
            with(|s| s.fetches.remove(&self.id));
            let body = lock(&self.body).take();
            let status = request.as_ref().and_then(|r| r.response()).map_or(0, |r| r.status());
            let result = match request {
                None => Err("no request".to_owned()),
                Some(_) if (300..400).contains(&status) => {
                    Err(format!("redirected ({status}), not followed"))
                }
                Some(r) if r.request_status() != UrlrequestStatus::SUCCESS => {
                    Err(format!("{:?}", r.request_error()))
                }
                Some(_) => {
                    body.map(|body| AppAnswer {
                        status: u16::try_from(status).unwrap_or(0),
                        body,
                    })
                    .ok_or_else(|| format!("more than {FETCH_LIMIT} bytes"))
                }
            };
            if let Some(tx) = lock(&self.answer).take() {
                let _ = tx.send(result);
            }
        }
    }
}

/// Starts downloading `url` into `path`; [`EngineEvent::FetchProgress`] and
/// [`EngineEvent::FetchedToFile`] follow with the id returned.
pub(crate) fn fetch_to_file(url: &str, path: &Path) -> u64 {
    let id = next_id().0;
    let (url, path) = (url.to_owned(), path.to_owned());
    // Posted: never start a URL request from inside another CEF callback (S2).
    post(move || {
        let fail = |why: String| {
            let _ = std::fs::remove_file(&path);
            emit(EngineEvent::FetchedToFile {
                id,
                result: Err(why),
            })
        };
        let file = match File::create(&path) {
            Ok(file) => file,
            Err(e) => return fail(format!("cannot create the file: {e}")),
        };
        let file = Arc::new(Mutex::new(Ok(BufWriter::new(file))));
        let client = Saving::new(id, path.clone(), file, Arc::new(Mutex::new(0)));
        if let Err(why) = request(id, &url, client) {
            fail(why.to_owned());
        }
    });
    id
}

// `file`: the file being written, or why writing it failed. `reported`: the bytes the last
// progress event gave.
// ponytail: written on the thread CEF calls back on (the UI thread), through a buffer; a writer
// thread if a large download is seen to stutter the window.
wrap_urlrequest_client! {
    struct Saving {
        id: u64,
        path: PathBuf,
        file: Arc<Mutex<Result<BufWriter<File>, String>>>,
        reported: Arc<Mutex<i64>>,
    }

    impl UrlrequestClient {
        fn on_download_progress(&self, _request: Option<&mut Urlrequest>, current: i64, total: i64) {
            let mut reported = lock(&self.reported);
            if current - *reported < 1 << 20 && current != total {
                return;
            }
            *reported = current;
            emit(EngineEvent::FetchProgress {
                id: self.id,
                received: u64::try_from(current).unwrap_or(0),
                total: u64::try_from(total).ok(),
            });
        }

        fn on_download_data(&self, _request: Option<&mut Urlrequest>, data: *const u8, data_length: usize) {
            if data.is_null() || data_length == 0 {
                return;
            }
            // SAFETY: CEF passes `data_length` readable bytes at `data`, valid during this call.
            let bytes = unsafe { std::slice::from_raw_parts(data, data_length) };
            let mut file = lock(&self.file);
            if let Ok(writer) = file.as_mut()
                && let Err(e) = writer.write_all(bytes)
            {
                *file = Err(format!("cannot write the file: {e}"));
            }
        }

        fn on_request_complete(&self, request: Option<&mut Urlrequest>) {
            with(|s| s.fetches.remove(&self.id));
            let written = std::mem::replace(&mut *lock(&self.file), Err("ended".into()))
                .and_then(|w| w.into_inner().map_err(|e| e.to_string()))
                .and_then(|f| {
                    f.sync_all()
                        .and_then(|()| f.metadata())
                        .map_err(|e| e.to_string())
                });
            let result = match request {
                None => Err("no request".to_owned()),
                Some(r) if r.request_status() != UrlrequestStatus::SUCCESS => {
                    Err(format!("{:?}", r.request_error()))
                }
                Some(r) => match r.response().map(|response| response.status()) {
                    Some(200) => written.map(|m| m.len()),
                    status => Err(format!("HTTP status {}", status.unwrap_or(0))),
                },
            };
            if result.is_err() {
                let _ = std::fs::remove_file(&self.path);
            }
            emit(EngineEvent::FetchedToFile {
                id: self.id,
                result,
            });
        }
    }
}

// `body`: the body so far; `None` once it grew past `FETCH_LIMIT`. (The macro takes no doc
// comments on fields.)
wrap_urlrequest_client! {
    struct Fetching {
        id: u64,
        body: Arc<Mutex<Option<Vec<u8>>>>,
    }

    impl UrlrequestClient {
        fn on_download_data(&self, _request: Option<&mut Urlrequest>, data: *const u8, data_length: usize) {
            if data.is_null() || data_length == 0 {
                return;
            }
            // SAFETY: CEF passes `data_length` readable bytes at `data`, valid during this call.
            let bytes = unsafe { std::slice::from_raw_parts(data, data_length) };
            let mut body = lock(&self.body);
            match body.as_mut() {
                Some(so_far) if so_far.len() + bytes.len() <= FETCH_LIMIT => {
                    so_far.extend_from_slice(bytes)
                }
                _ => *body = None,
            }
        }

        fn on_request_complete(&self, request: Option<&mut Urlrequest>) {
            with(|s| s.fetches.remove(&self.id));
            let body = lock(&self.body).take();
            let result = match request {
                None => Err("no request".to_owned()),
                Some(r) if r.request_status() != UrlrequestStatus::SUCCESS => {
                    Err(format!("{:?}", r.request_error()))
                }
                Some(r) => match r.response().map(|response| response.status()) {
                    Some(200) => body.ok_or_else(|| format!("more than {FETCH_LIMIT} bytes")),
                    status => Err(format!("HTTP status {}", status.unwrap_or(0))),
                },
            };
            emit(EngineEvent::Fetched { id: self.id, result });
        }
    }
}

/// Asks for the HTML of `view`'s main frame; [`EngineEvent::PageSource`] follows with the id.
pub(crate) fn page_source(view: ViewId) -> u64 {
    let id = next_id().0;
    match tab_browser(view).and_then(|b| b.main_frame()) {
        // CEF serializes the frame's DOM in the renderer and calls back on the UI thread.
        Some(frame) => frame.source(Some(&mut Source::new(id))),
        // Posted: never call the app from inside one of its calls into the engine.
        None => post(move || emit(EngineEvent::PageSource { id, html: None })),
    }
    id
}

wrap_string_visitor! {
    struct Source {
        id: u64,
    }

    impl CefStringVisitor {
        fn visit(&self, string: Option<&CefString>) {
            let html = string.map(CefString::to_string);
            emit(EngineEvent::PageSource { id: self.id, html });
        }
    }
}
