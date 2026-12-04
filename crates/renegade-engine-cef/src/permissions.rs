//! Permission prompts (docs/specs/personas.md, "What sites are told": geolocation). A page's
//! question for the location comes here instead of Chrome's prompt (S4: `on_show_permission_
//! prompt`, which Chrome style calls before it would show its own) and goes to the app, which
//! answers with [`answer`]. Every other question stays Chrome's (D19).
//!
//! The location a page then gets is the persona's place unless the app's overrides say
//! otherwise (`identity`, `Overrides::location`): so before a question is answered, the tab's
//! overrides are worked out again, which the app may just have changed ("Send my real
//! location").

use super::{emit, post, tab_browser};
use cef::*;
use renegade_engine::{Answer, Asked, EngineEvent, ViewId};
use std::{cell::RefCell, collections::HashMap};

/// `CEF_PERMISSION_TYPE_GEOLOCATION`.
const GEOLOCATION: u32 = 256;

thread_local! {
    /// The questions waiting for the app, by prompt id: their tab and how to answer them.
    static PROMPTS: RefCell<HashMap<u64, (ViewId, PermissionPromptCallback)>> = RefCell::default();
}

pub(crate) fn handler(view: ViewId) -> PermissionHandler {
    Prompts::new(view)
}

/// The app's answer to question `id` (unknown or gone: nothing).
pub(crate) fn answer(id: u64, answer: Answer) {
    let Some((view, callback)) = PROMPTS.with_borrow_mut(|p| p.remove(&id)) else {
        return;
    };
    if answer == Answer::Allow
        && let Some(browser) = tab_browser(view)
    {
        crate::identity::refresh(view, &browser);
    }
    callback.cont(match answer {
        Answer::Allow => PermissionRequestResult::ACCEPT,
        Answer::Deny => PermissionRequestResult::DENY,
        Answer::Dismiss => PermissionRequestResult::DISMISS,
    });
}

wrap_permission_handler! {
    struct Prompts {
        view: ViewId,
    }

    impl PermissionHandler {
        fn on_show_permission_prompt(
            &self,
            _browser: Option<&mut Browser>,
            prompt_id: u64,
            requesting_origin: Option<&CefString>,
            requested_permissions: u32,
            callback: Option<&mut PermissionPromptCallback>,
        ) -> i32 {
            let Some(callback) = callback.filter(|_| requested_permissions == GEOLOCATION) else {
                return 0;
            };
            let view = self.view;
            PROMPTS.with_borrow_mut(|p| p.insert(prompt_id, (view, callback.clone())));
            let origin = requesting_origin.map(CefString::to_string).unwrap_or_default();
            post(move || emit(EngineEvent::PermissionAsked { view, id: prompt_id, origin, asked: Asked::Location }));
            1
        }

        // The question went without an answer from us: its tab closed, or it navigated away.
        fn on_dismiss_permission_prompt(&self, _browser: Option<&mut Browser>, prompt_id: u64, _result: PermissionRequestResult) {
            if PROMPTS.with_borrow_mut(|p| p.remove(&prompt_id)).is_some() {
                let view = self.view;
                post(move || emit(EngineEvent::PermissionGone { view, id: prompt_id }));
            }
        }
    }
}
