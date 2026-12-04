//! A page's own popup window (D162): `window.open` with a size, from a click. Sign-in with
//! Google, Microsoft or Apple, and payment providers, open one and wait for it to post its answer
//! back through `window.opener`; opened as one of our tabs it has no opener, and the sign-in
//! fails ("Unable to get profile information from Google" on Figma). So it is a browser of the
//! engine's own, with its opener, in the opener's persona (a popup always shares its opener's
//! request context), behind Shield (station 2 hangs on that context), with the opener's renderer
//! data (identity layer 2, the page agent's rules).
//!
//! It sits as a native child in a plain Views window of ours, as tabs sit in the shell's (D16):
//! made with a parent, a Chrome style browser becomes that window's child (it landed inside
//! Renegade's window), and made without one it is Chrome's own tabbed window, with Chrome's menu
//! and new-tab button (both seen live, D162). The window's title starts with the site, as there
//! is no address bar.
//!
//! ponytail: not a tab. It has no identity layer 1 (cores and location reach it unchanged), no
//! ledger of its own (its requests are checked with no tab), no vault fill, no Renegade
//! shortcuts. The upgrade path is a tab that keeps its opener, which CEF's windowed tabs cannot
//! be (D16).

use super::{State, ViewId, cs, emit, icon, maybe_quit, next_id, open_event, post, win, with};
use cef::*;

/// A popup window and its browser, once made.
pub(crate) struct WebPopup {
    key: ViewId,
    /// The Renegade window of its opener, which takes it along when it closes.
    owner: ViewId,
    frame: Window,
    browser: Option<Browser>,
}

/// What a page asked for opens as its own popup window: a scripted popup (a size was given) the
/// user clicked for. Without a click it stays a tab, as before.
pub(crate) fn wanted(disposition: WindowOpenDisposition, user_gesture: i32) -> bool {
    disposition == WindowOpenDisposition::NEW_POPUP && user_gesture != 0
}

/// A popup's size when the page gives none, in DIP.
const DEFAULT_SIZE: (i32, i32) = (500, 600);

/// The popup's window in screen DIP: the page's size and place; what it left out, a default
/// size centred on `owner` (the opener's window). At least 100 DIP a side.
fn bounds(features: Option<&PopupFeatures>, owner: &Rect) -> Rect {
    let f = features.cloned().unwrap_or_default();
    let width = if f.width_set != 0 {
        f.width
    } else {
        DEFAULT_SIZE.0
    }
    .max(100);
    let height = if f.height_set != 0 {
        f.height
    } else {
        DEFAULT_SIZE.1
    }
    .max(100);
    let x = if f.x_set != 0 {
        f.x
    } else {
        owner.x + (owner.width - width) / 2
    };
    let y = if f.y_set != 0 {
        f.y
    } else {
        owner.y + (owner.height - height) / 2
    };
    Rect {
        x,
        y,
        width,
        height,
    }
}

/// Makes the popup's window and fills in its browser's place, client and renderer data, for a
/// page of tab `opener`. `None` when the opener is no tab (the shell): it then goes the old way.
pub(crate) fn prepare(
    opener: ViewId,
    features: Option<&PopupFeatures>,
    window_info: Option<&mut WindowInfo>,
    client: Option<&mut Option<Client>>,
    extra_info: Option<&mut Option<DictionaryValue>>,
) -> Option<()> {
    let (window_info, client) = (window_info?, client?);
    let (owner, owner_window, extra) = with(|s: &mut State| {
        let tab = s.tabs.iter().find(|t| t.view == opener)?;
        let (owner, extra) = (tab.window, tab.extra.as_ref().and_then(|e| e.copy(0)));
        Some((owner, s.win(owner)?.window.clone()?, extra))
    })
    .flatten()?;
    let key = next_id();
    let rect = bounds(features, &owner_window.bounds());
    let frame = window_create_top_level(Some(&mut PopupFrame::new(key, rect)))?;
    // Its size is put right once it exists (`fit`): CEF scales what it is given here again.
    let area = frame.client_area_bounds_in_screen();
    let inside = Rect {
        x: 0,
        y: 0,
        width: area.width,
        height: area.height,
    };
    *window_info = WindowInfo {
        // A popup takes its opener's style.
        runtime_style: RuntimeStyle::CHROME,
        ..Default::default()
    }
    .set_as_child(frame.window_handle(), &inside);
    *client = Some(PopupClient::new(opener, key));
    if let Some(extra_info) = extra_info {
        *extra_info = extra;
    }
    with(|s| {
        s.web_popups.push(WebPopup {
            key,
            owner,
            frame,
            browser: None,
        })
    });
    Some(())
}

/// Closes the popups of Renegade window `owner`, which is closing.
pub(crate) fn close_all(owner: ViewId) {
    let hosts = with(|s| {
        let mine = s.web_popups.iter().filter(|p| p.owner == owner);
        mine.filter_map(|p| p.browser.as_ref()?.host())
            .collect::<Vec<_>>()
    });
    for host in hosts.unwrap_or_default() {
        host.close_browser(1);
    }
}

/// The browser of popup `key`, once made.
fn host(key: ViewId) -> Option<BrowserHost> {
    with(|s| {
        s.web_popups
            .iter()
            .find(|p| p.key == key)?
            .browser
            .as_ref()?
            .host()
    })
    .flatten()
}

/// The browser of popup `key` fills its window's client area.
fn fit(key: ViewId) {
    if let Some(host) = host(key) {
        win::fill_parent(host.window_handle());
    }
}

/// The window's title: the site first, so the address a password goes to is in sight.
fn title(url: &str, page_title: &str) -> String {
    let host = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = host.split(['/', '?', '#']).next().unwrap_or_default();
    match page_title.is_empty() || page_title == url {
        true => host.to_owned(),
        false => format!("{host} — {page_title}"),
    }
}

wrap_window_delegate! {
    struct PopupFrame {
        key: ViewId,
        bounds: Rect,
    }

    impl ViewDelegate {}

    impl PanelDelegate {}

    // The binding answers "no" for every method left out (see ShellWindow).
    impl WindowDelegate {
        fn can_resize(&self, _window: Option<&mut Window>) -> i32 {
            1
        }

        fn can_minimize(&self, _window: Option<&mut Window>) -> i32 {
            1
        }

        fn initial_bounds(&self, _window: Option<&mut Window>) -> Rect {
            self.bounds.clone()
        }

        fn on_window_created(&self, window: Option<&mut Window>) {
            let Some(window) = window else { return };
            window.set_window_icon(icon(&[(1.0, 16), (1.5, 24), (2.0, 32)]).as_mut());
            window.show();
        }

        fn on_window_bounds_changed(&self, _window: Option<&mut Window>, _new_bounds: Option<&Rect>) {
            fit(self.key);
        }

        // The page closes first (it may ask "Leave site?"); its browser's end closes the window.
        fn can_close(&self, _window: Option<&mut Window>) -> i32 {
            match host(self.key) {
                Some(host) => {
                    host.close_browser(0);
                    0
                }
                None => 1,
            }
        }
    }
}

wrap_client! {
    struct PopupClient {
        opener: ViewId,
        key: ViewId,
    }

    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(PopupLifeSpan::new(self.opener, self.key))
        }

        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(PopupDisplay::new(self.key))
        }
    }
}

wrap_life_span_handler! {
    struct PopupLifeSpan {
        opener: ViewId,
        key: ViewId,
    }

    impl LifeSpanHandler {
        // A popup's own popup: the same rule, for the same opener tab.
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
            if wanted(target_disposition, user_gesture)
                && prepare(self.opener, popup_features, window_info, client, extra_info).is_some()
            {
                return 0;
            }
            emit(open_event(self.opener, target_url, target_disposition));
            1
        }

        fn on_after_created(&self, browser: Option<&mut Browser>) {
            with(|s| {
                s.open_browsers += 1;
                let popup = s.web_popups.iter_mut().find(|p| p.key == self.key);
                if let (Some(popup), Some(browser)) = (popup, browser) {
                    popup.browser = Some(browser.clone());
                }
            });
            // Posted: CEF places and shows the child window after this callback.
            let key = self.key;
            post(move || fit(key));
        }

        fn on_before_close(&self, _browser: Option<&mut Browser>) {
            let frame = with(|s| {
                s.open_browsers = s.open_browsers.saturating_sub(1);
                let at = s.web_popups.iter().position(|p| p.key == self.key)?;
                Some(s.web_popups.remove(at).frame)
            });
            if let Some(frame) = frame.flatten() {
                frame.close();
            }
            maybe_quit();
        }
    }
}

wrap_display_handler! {
    struct PopupDisplay {
        key: ViewId,
    }

    impl DisplayHandler {
        fn on_title_change(&self, browser: Option<&mut Browser>, page_title: Option<&CefString>) {
            let Some(browser) = browser else { return };
            let url = browser.main_frame().map(|f| CefString::from(&f.url()).to_string());
            let page_title = page_title.map(CefString::to_string).unwrap_or_default();
            let text = title(&url.unwrap_or_default(), &page_title);
            let frame = with(|s| s.web_popups.iter().find(|p| p.key == self.key).map(|p| p.frame.clone()));
            if let Some(frame) = frame.flatten() {
                frame.set_title(Some(&cs(&text)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clicked_scripted_popup_is_a_window_and_the_rest_stay_tabs() {
        assert!(wanted(WindowOpenDisposition::NEW_POPUP, 1));
        assert!(!wanted(WindowOpenDisposition::NEW_POPUP, 0));
        assert!(!wanted(WindowOpenDisposition::NEW_FOREGROUND_TAB, 1));
        assert!(!wanted(WindowOpenDisposition::NEW_WINDOW, 1));
    }

    #[test]
    fn the_pages_size_and_place_are_kept_and_the_rest_centred_on_the_opener() {
        let owner = Rect {
            x: 100,
            y: 50,
            width: 1400,
            height: 900,
        };
        let asked = PopupFeatures {
            x: 30,
            x_set: 1,
            width: 480,
            width_set: 1,
            height: 20,
            height_set: 1,
            ..Default::default()
        };
        let parts = |r: Rect| (r.x, r.y, r.width, r.height);
        assert_eq!(parts(bounds(Some(&asked), &owner)), (30, 450, 480, 100));
        assert_eq!(parts(bounds(None, &owner)), (550, 200, 500, 600));
    }

    #[test]
    fn the_title_starts_with_the_site() {
        let url = "https://accounts.google.com/o/oauth2/auth?x=1";
        assert_eq!(title(url, "Sign in"), "accounts.google.com — Sign in");
        assert_eq!(title(url, url), "accounts.google.com");
        assert_eq!(title("about:blank", ""), "about:blank");
    }
}
