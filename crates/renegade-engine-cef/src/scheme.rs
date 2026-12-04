//! The `renegade://` scheme (spike S6, ARCHITECTURE §9): the shell's pages and its RPC, and the
//! few public pages a tab may show. Who can reach what is enforced three times:
//!
//! 1. The scheme is `DISPLAY_ISOLATED`: the engine refuses every load, frame, fetch and
//!    navigation to it from a page of another scheme, before any handler runs.
//! 2. The handler for every host, `shell` included, is registered only on the shell's own
//!    request context. The tab context gets handlers for the public hosts alone.
//! 3. On the shell's context, only the shells' browsers and the lists over the tabs (a shell's
//!    own page, in a window of its own) are served (not `Origin`, which the shell's own requests
//!    send as `null`), and only from a frame showing a shell page ([`shell_page`]). Neither
//!    browser can leave the shell's pages: `on_before_browse` refuses (S6, "The shell's
//!    browsers stay on the shell").

use crate::{cs, lock, post};
use cef::*;
use renegade_engine::{PageRequest, PageResponse, ViewId};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

const SCHEME: &str = "renegade";

/// The shells' browsers and the lists over the tabs
/// ([`renegade_engine::Engine::create_popup`]), by identifier, with the window (its shell's view)
/// each is in. Read on the IO thread. ponytail: never pruned; a few entries a window opened.
static SHELL_BROWSERS: Mutex<Vec<(i32, ViewId)>> = Mutex::new(Vec::new());

/// In every process: the scheme has to be known to the renderers too.
pub fn register(registrar: &mut SchemeRegistrar) {
    let options = [
        SchemeOptions::STANDARD,
        SchemeOptions::SECURE,
        SchemeOptions::CORS_ENABLED,
        SchemeOptions::FETCH_ENABLED,
        SchemeOptions::DISPLAY_ISOLATED,
    ]
    .iter()
    .fold(0, |all, option| all | option.get_raw());
    registrar.add_custom_scheme(Some(&cs(SCHEME)), options);
}

/// `browser` is window `window`'s shell, or its list, which is the shell's page too.
pub fn set_shell_browser(browser: &Browser, window: ViewId) {
    lock(&SHELL_BROWSERS).push((browser.identifier(), window));
}

/// The window of browser `id`, if it is a shell's or a list's.
fn shell_window(id: i32) -> Option<ViewId> {
    let shells = lock(&SHELL_BROWSERS);
    shells.iter().find(|(b, _)| *b == id).map(|(_, w)| *w)
}

pub fn is_shell(id: i32) -> bool {
    shell_window(id).is_some()
}

/// Whether a frame at `url` may act as the shell: a shell page, or nothing yet (the first load,
/// before a page has committed).
pub fn shell_page(url: &str) -> bool {
    url.is_empty() || url.starts_with("renegade://shell/")
}

/// On the global context, which is the shell's: every host, for the shell's browser only.
pub fn serve_shell() {
    register_scheme_handler_factory(Some(&cs(SCHEME)), None, Some(&mut Pages::new(false)));
}

/// On the tab context: the public hosts, and nothing else.
pub fn serve_public(context: &mut RequestContext, hosts: &[&str]) {
    for host in hosts {
        context.register_scheme_handler_factory(
            Some(&cs(SCHEME)),
            Some(&cs(host)),
            Some(&mut Pages::new(true)),
        );
    }
}

wrap_scheme_handler_factory! {
    struct Pages {
        public: bool,
    }

    impl SchemeHandlerFactory {
        // IO thread.
        fn create(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _scheme_name: Option<&CefString>,
            request: Option<&mut Request>,
        ) -> Option<ResourceHandler> {
            let request = request?;
            let frame_url = frame.as_ref().map(|f| CefString::from(&f.url()).to_string());
            let window = browser
                .and_then(|b| shell_window(b.identifier()))
                .filter(|_| frame_url.as_deref().is_some_and(shell_page));
            let from_shell = window.is_some();
            let url = CefString::from(&request.url()).to_string();
            if !self.public && !from_shell {
                log::warn!("refused {url}: not the shell");
                return Some(Answer::ready(PageResponse {
                    status: 403,
                    mime: "text/plain".into(),
                    body: b"renegade:// is for the shell".to_vec(),
                    ..Default::default()
                }));
            }
            let page = PageRequest {
                url,
                method: CefString::from(&request.method()).to_string(),
                body: post_body(request),
                from_shell,
                window: window.unwrap_or_default(),
                frame_url: frame_url.unwrap_or_default(),
                main_frame: frame.is_some_and(|f| f.is_main() != 0),
            };
            Some(Answer::new(
                Arc::new(Mutex::new(Some(page))),
                Arc::default(),
                Arc::default(),
                Arc::default(),
            ))
        }
    }
}

impl Answer {
    fn ready(response: PageResponse) -> ResourceHandler {
        Answer::new(
            Arc::default(),
            Arc::new(Mutex::new(Some(response))),
            Arc::default(),
            Arc::default(),
        )
    }
}

/// Where CEF wants the next bytes of a trickled response; valid until its callback runs or the
/// request is cancelled (`Answer::cancelled`, checked under the same lock).
struct Out(*mut u8);
// SAFETY: only written by the delayed task, under the `cancelled` lock, while CEF keeps it alive.
unsafe impl Send for Out {}

/// A trickled response sends this much every [`TRICKLE_MS`].
const TRICKLE_CHUNK: usize = 64 * 1024;
const TRICKLE_MS: i64 = 200;

fn post_body(request: &mut Request) -> Vec<u8> {
    let Some(post) = request.post_data() else {
        return Vec::new();
    };
    let mut elements = vec![None; post.element_count()];
    post.elements(Some(&mut elements));
    let mut bytes = Vec::new();
    for element in elements.into_iter().flatten() {
        let mut chunk = vec![0u8; element.bytes_count()];
        let read = element.bytes(chunk.len(), chunk.as_mut_ptr());
        chunk.truncate(read);
        bytes.extend(chunk);
    }
    bytes
}

wrap_resource_handler! {
    struct Answer {
        request: Arc<Mutex<Option<PageRequest>>>,
        response: Arc<Mutex<Option<PageResponse>>>,
        sent: Arc<AtomicUsize>,
        cancelled: Arc<Mutex<bool>>,
    }

    impl ResourceHandler {
        // IO thread. The app answers on the UI thread; the response follows when it has.
        fn open(
            &self,
            _request: Option<&mut Request>,
            handle_request: Option<&mut i32>,
            callback: Option<&mut Callback>,
        ) -> i32 {
            let (Some(handle_request), Some(callback)) = (handle_request, callback) else {
                return 0;
            };
            let Some(page) = lock(&self.request).take() else {
                *handle_request = 1;
                return 1;
            };
            *handle_request = 0;
            let response = self.response.clone();
            let callback = callback.clone();
            post(move || {
                let answer = match crate::DELEGATE.get() {
                    Some(delegate) => delegate.on_page_request(page),
                    None => PageResponse { status: 503, ..Default::default() },
                };
                *lock(&response) = Some(answer);
                callback.cont();
            });
            1
        }

        fn response_headers(
            &self,
            response: Option<&mut Response>,
            response_length: Option<&mut i64>,
            _redirect_url: Option<&mut CefString>,
        ) {
            let answer = lock(&self.response);
            let (status, mime, length) = match answer.as_ref() {
                Some(a) => (a.status, a.mime.as_str(), a.body.len()),
                None => (500, "text/plain", 0),
            };
            let download_name = answer.as_ref().and_then(|a| a.download_name.as_deref());
            let csp = answer.as_ref().and_then(|a| a.csp);
            if let Some(response) = response {
                response.set_status(i32::from(status));
                response.set_mime_type(Some(&cs(mime)));
                // Pages here load nothing from elsewhere, and nothing may frame them.
                let csp = csp.unwrap_or("default-src 'self'; img-src 'self' data:; frame-ancestors 'none'");
                response.set_header_by_name(Some(&cs("Content-Security-Policy")), Some(&cs(csp)), 1);
                response.set_header_by_name(Some(&cs("Cache-Control")), Some(&cs("no-store")), 1);
                if let Some(name) = download_name.filter(|n| !n.contains(['"', '\\', '\r', '\n'])) {
                    let disposition = format!("attachment; filename=\"{name}\"");
                    response.set_header_by_name(Some(&cs("Content-Disposition")), Some(&cs(&disposition)), 1);
                }
            }
            if let Some(response_length) = response_length {
                *response_length = length as i64;
            }
        }

        fn read(
            &self,
            data_out: *mut u8,
            bytes_to_read: i32,
            bytes_read: Option<&mut i32>,
            callback: Option<&mut ResourceReadCallback>,
        ) -> i32 {
            let answer = lock(&self.response);
            let body = answer.as_ref().map_or(&[][..], |a| a.body.as_slice());
            let start = self.sent.load(Ordering::Relaxed).min(body.len());
            let count = (body.len() - start).min(usize::try_from(bytes_to_read).unwrap_or(0));
            let trickle = answer.as_ref().is_some_and(|a| a.trickle);
            if trickle && count > 0 {
                let (Some(callback), Some(bytes_read)) = (callback, bytes_read) else {
                    return 0;
                };
                // Later: report nothing now, fill `data_out` and call back after a while.
                *bytes_read = 0;
                let count = count.min(TRICKLE_CHUNK);
                let (out, callback) = (Out(data_out), callback.clone());
                let (response, sent, cancelled) = (self.response.clone(), self.sent.clone(), self.cancelled.clone());
                crate::post_delayed(ThreadId::IO, TRICKLE_MS, move || {
                    let cancelled = lock(&cancelled);
                    if *cancelled {
                        return;
                    }
                    let answer = lock(&response);
                    let Some(body) = answer.as_ref().map(|a| &a.body[start..start + count]) else {
                        return;
                    };
                    let out = out;
                    // SAFETY: CEF keeps `data_out` (at least `count` bytes) valid until this
                    // callback runs; a cancel would have set the flag we hold the lock of.
                    unsafe { std::ptr::copy_nonoverlapping(body.as_ptr(), out.0, count) };
                    sent.store(start + count, Ordering::Relaxed);
                    callback.cont(count as i32);
                });
                return 1;
            }
            // SAFETY: CEF guarantees `data_out` points at `bytes_to_read` writable bytes, and
            // `count` is at most that.
            unsafe { std::ptr::copy_nonoverlapping(body[start..].as_ptr(), data_out, count) };
            self.sent.store(start + count, Ordering::Relaxed);
            if let Some(bytes_read) = bytes_read {
                *bytes_read = count as i32;
            }
            (count > 0) as i32
        }

        fn cancel(&self) {
            *lock(&self.cancelled) = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::shell_page;

    #[test]
    fn only_a_shell_page_acts_as_the_shell() {
        assert!(shell_page("renegade://shell/"));
        assert!(shell_page("renegade://shell/list.html"));
        assert!(shell_page(""));
        assert!(!shell_page("https://example.org/"));
        assert!(!shell_page("renegade://settings/"));
        assert!(!shell_page("renegade://shellfish/"));
        assert!(!shell_page("about:blank"));
    }
}
