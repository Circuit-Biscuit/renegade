//! The Win32 calls that tabs in native child windows need (D16, spike S6).

use cef::sys::{HWND as CefHwnd, cef_window_handle_t};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook},
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, GetFocus, SetFocus, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
        },
        WindowsAndMessaging::{
            EVENT_OBJECT_PARENTCHANGE, GA_ROOT, GetAncestor, GetClientRect, GetParent,
            GetWindowInfo, HWND_TOP, IsChild, OBJID_WINDOW, SW_HIDE, SWP_HIDEWINDOW,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
            SetForegroundWindow, SetParent, SetWindowPos, ShowWindow, WINDOWINFO,
            WINEVENT_OUTOFCONTEXT, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_NOACTIVATE,
            WS_EX_TOOLWINDOW, WS_POPUP, WindowFromPoint,
        },
    },
};

pub(crate) fn hwnd(handle: cef_window_handle_t) -> HWND {
    handle.0.cast()
}

/// Moves a tab's child window to `rect` (client pixels of its parent) and shows it, above the
/// shell: Views draws the shell into the parent window itself, so a child window on top covers
/// it (S6). Or hides it, where it is: a hidden tab's window is never moved or resized, as that
/// made Chromium count its page visible again, drawing unseen (S6, "Split view"); it takes its
/// place when shown.
pub fn place_child(child: cef_window_handle_t, rect: &cef::Rect, visible: bool) {
    let (x, y, width, height, flags) = child_position(rect, visible);
    // SAFETY: positions a child window CEF created for us, on the thread that owns it.
    unsafe { SetWindowPos(hwnd(child), HWND_TOP, x, y, width, height, flags) };
}

/// `SetWindowPos`'s place, size and flags for [`place_child`].
fn child_position(rect: &cef::Rect, visible: bool) -> (i32, i32, i32, i32, u32) {
    match visible {
        true => (
            rect.x,
            rect.y,
            rect.width,
            rect.height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        ),
        false => (
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_HIDEWINDOW | SWP_NOMOVE | SWP_NOSIZE,
        ),
    }
}

/// The list over the tabs: a frameless top-level window (owned by ours, so above it), hidden
/// until placed.
pub const POPUP_STYLE: u32 = WS_POPUP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS;
/// Never activated, by a click either, and not in the taskbar or Alt+Tab.
pub const POPUP_EX_STYLE: u32 = WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
/// An extension's popup: like the list, out of the taskbar, but it takes the keyboard.
pub const EXTENSION_POPUP_EX_STYLE: u32 = WS_EX_TOOLWINDOW;

/// Makes the top-level window of `handle` the active one, so it gets the keyboard.
pub fn activate(handle: cef_window_handle_t) {
    unsafe { SetForegroundWindow(GetAncestor(hwnd(handle), GA_ROOT)) };
}

/// Makes `child` fill its parent's client area (a page's popup in its window, D162).
pub fn fill_parent(child: cef_window_handle_t) {
    let child = hwnd(child);
    let mut area = RECT::default();
    // SAFETY: reads and positions windows of ours, on the thread that owns them.
    unsafe {
        if GetClientRect(GetParent(child), &mut area) != 0 {
            SetWindowPos(
                child,
                HWND_TOP,
                0,
                0,
                area.right,
                area.bottom,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
    }
}

/// Moves the list's window to `rect`, in client pixels of `owner`, shown or hidden, without
/// activating it.
pub fn place_popup(
    popup: cef_window_handle_t,
    owner: cef_window_handle_t,
    rect: &cef::Rect,
    visible: bool,
) {
    let mut info = WINDOWINFO {
        cbSize: size_of::<WINDOWINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: a read-only query on our own window, into a struct sized as the call asks.
    if unsafe { GetWindowInfo(hwnd(owner), &mut info) } == 0 {
        return;
    }
    let RECT { left, top, .. } = info.rcClient;
    let show = if visible {
        SWP_SHOWWINDOW
    } else {
        SWP_HIDEWINDOW
    };
    // SAFETY: positions a window CEF created for us, on the thread that owns it.
    unsafe {
        SetWindowPos(
            hwnd(popup),
            HWND_TOP,
            left + rect.x,
            top + rect.y,
            rect.width,
            rect.height,
            SWP_NOACTIVATE | show,
        )
    };
}

/// Moves a tab's child window into another of our windows (D140, S9).
pub fn set_parent(child: cef_window_handle_t, parent: cef_window_handle_t) {
    // SAFETY: reparents a child window CEF created for us into a top-level window of ours, both
    // owned by this thread.
    unsafe { SetParent(hwnd(child), hwnd(parent)) };
}

/// The top-level window seen at screen point (`x`, `y`), in pixels: the one on top there,
/// whichever program it belongs to (D143).
pub fn top_level_at(x: i32, y: i32) -> cef_window_handle_t {
    // SAFETY: read-only queries on the window under a point.
    let root = unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) };
    CefHwnd(root.cast())
}

/// Puts a tab's child window back on top of its siblings, where it is and as it is.
pub fn raise(child: cef_window_handle_t) {
    // SAFETY: re-stacks a child window CEF created for us, on the thread that owns it.
    unsafe {
        SetWindowPos(
            hwnd(child),
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    };
}

/// From now on, whenever a window of this process is moved into another parent (`SetParent`),
/// calls [`crate::on_child_moved_in`] with the new parent. The calls come on this thread, from
/// its message loop. False if Windows refused. ponytail: never removed; it ends with the process.
pub fn watch_new_children() -> bool {
    // SAFETY: registers a callback that lives as long as the program, for this process only.
    let hook = unsafe {
        SetWinEventHook(
            EVENT_OBJECT_PARENTCHANGE,
            EVENT_OBJECT_PARENTCHANGE,
            std::ptr::null_mut(),
            Some(parent_changed),
            std::process::id(),
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
    !hook.is_null()
}

unsafe extern "system" fn parent_changed(
    _hook: HWINEVENTHOOK,
    _event: u32,
    window: HWND,
    object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    if object != OBJID_WINDOW || window.is_null() {
        return;
    }
    // SAFETY: a read-only query on a window handle.
    let parent = unsafe { GetParent(window) };
    if !parent.is_null() {
        crate::on_child_moved_in(CefHwnd(parent.cast()));
    }
}

/// Hides the top-level window that holds `handle`.
pub fn hide_top_level(handle: cef_window_handle_t) {
    // SAFETY: hides a window Chrome created in this process, on its UI thread.
    unsafe { ShowWindow(GetAncestor(hwnd(handle), GA_ROOT), SW_HIDE) };
}

/// Whether `inner` is `outer` or one of its descendants.
pub fn contains(outer: cef_window_handle_t, inner: cef_window_handle_t) -> bool {
    let (outer, inner) = (hwnd(outer), hwnd(inner));
    // SAFETY: a read-only query on window handles.
    !inner.is_null() && (inner == outer || unsafe { IsChild(outer, inner) } != 0)
}

/// Whether Win32 keyboard focus is in `window` or one of its descendants. Only meaningful on
/// the UI thread, which owns every window here.
pub fn has_focus(window: cef_window_handle_t) -> bool {
    // SAFETY: a read-only query.
    let focus = unsafe { GetFocus() };
    contains(window, CefHwnd(focus.cast()))
}

/// Gives Win32 keyboard focus to `window`, which belongs to this thread.
pub fn set_focus(window: cef_window_handle_t) {
    // SAFETY: focuses a window of this thread.
    unsafe { SetFocus(hwnd(window)) };
}

/// Whether a mouse button is held down right now.
pub fn mouse_button_down() -> bool {
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
        .into_iter()
        // SAFETY: a read-only query of the input state. The high bit means "down".
        .any(|key| unsafe { GetAsyncKeyState(i32::from(key)) } < 0)
}

/// Puts `text` on the clipboard, as Unicode text. False if the clipboard could not be had (another
/// program holding it).
pub fn copy_text(text: &str) -> bool {
    use windows_sys::Win32::{
        Foundation::GlobalFree,
        System::{
            DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            Ole::CF_UNICODETEXT,
        },
    };
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    // SAFETY: the documented sequence: the memory is the system's once SetClipboardData took
    // it, and freed here only when it did not; every pointer is checked before use.
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return false;
        }
        let mut done = false;
        if EmptyClipboard() != 0 {
            let memory = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2);
            if !memory.is_null() {
                let target = GlobalLock(memory).cast::<u16>();
                if !target.is_null() {
                    std::ptr::copy_nonoverlapping(wide.as_ptr(), target, wide.len());
                    GlobalUnlock(memory);
                    done = !SetClipboardData(u32::from(CF_UNICODETEXT), memory).is_null();
                }
                if !done {
                    GlobalFree(memory);
                }
            }
        }
        CloseClipboard();
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hidden_tab_window_is_never_moved_or_resized() {
        let rect = cef::Rect {
            x: 10,
            y: 20,
            width: 300,
            height: 200,
        };
        let (_, _, _, _, hide) = child_position(&rect, false);
        assert_ne!(hide & SWP_HIDEWINDOW, 0);
        assert_eq!(hide & (SWP_NOMOVE | SWP_NOSIZE), SWP_NOMOVE | SWP_NOSIZE);
        assert_eq!(hide & SWP_SHOWWINDOW, 0);
        let (x, y, width, height, show) = child_position(&rect, true);
        assert_eq!((x, y, width, height), (10, 20, 300, 200));
        assert_eq!(
            show & (SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE),
            SWP_SHOWWINDOW
        );
        assert_ne!(hide & SWP_NOACTIVATE, 0);
        assert_ne!(show & SWP_NOACTIVATE, 0);
    }
}
