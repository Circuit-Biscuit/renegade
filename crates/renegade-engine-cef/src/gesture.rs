//! Mouse gestures (D174, docs/specs/experience.md): a mouse hook on CEF's UI thread, where every
//! tab's window lives, and a see-through window that draws the trail and the action's name.
//!
//! Only real input counts: the hook sees the messages Windows makes from the mouse, before the
//! page does. Nothing a page's script does (made-up events, `contextmenu` handlers) reaches it.
//! The right button's press, its moves and its release still reach the page as they are; a
//! stroke only keeps the context menu shut. Alt + left's press is held back, and given back as
//! a plain click if no stroke followed.

use std::{
    cell::{Cell, RefCell},
    ptr::null_mut,
};

use cef::{ImplBrowser, ImplBrowserHost};
use log::warn;
use renegade_engine::{
    EngineEvent, ViewId,
    gesture::{Gesture, GestureSetup, Stroke},
};
use windows_sys::Win32::{
    Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
    Graphics::Gdi::{
        BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DT_NOPREFIX, DT_SINGLELINE,
        DeleteObject, DrawTextW, EndPaint, FillRect, GetTextExtentPoint32W, InvalidateRect,
        PAINTSTRUCT, PS_SOLID, Polyline, ScreenToClient, SelectObject, SetBkMode, SetTextColor,
        TRANSPARENT, UpdateWindow,
    },
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{GetKeyState, VK_LBUTTON, VK_MENU},
        WindowsAndMessaging::{
            CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, GA_ROOT, GetAncestor,
            GetClientRect, GetWindowRect, HHOOK, HTTRANSPARENT, IsChild, LWA_ALPHA, LWA_COLORKEY,
            MOUSEHOOKSTRUCT, MOUSEHOOKSTRUCTEX, PostMessageW, RegisterClassW, SWP_NOACTIVATE,
            SWP_SHOWWINDOW, SetLayeredWindowAttributes, SetWindowPos, SetWindowsHookExW, WH_MOUSE,
            WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST,
            WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
            WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
        },
    },
};

/// A gesture under way: the right button (or Alt + left) held in a tab.
struct Live {
    view: ViewId,
    host: HWND,
    /// Alt + left, not the right button.
    left: bool,
    stroke: Stroke,
    /// The setup's distance in this screen's pixels.
    distance: i32,
    /// Where it began, in CSS pixels of the page.
    at: (i32, i32),
    /// The pointer's path, in screen pixels.
    points: Vec<POINT>,
    /// A rocker or the wheel was used: the menu stays shut.
    used: bool,
    /// Esc: nothing runs.
    cancelled: bool,
    overlay: HWND,
}

/// What the overlay paints, in its own pixels.
#[derive(Default)]
struct Draw {
    trail: Vec<POINT>,
    label: String,
    scale: f64,
}

thread_local! {
    static SETUP: RefCell<GestureSetup> = RefCell::default();
    static HOOK: Cell<HHOOK> = const { Cell::new(null_mut()) };
    static LIVE: RefCell<Option<Live>> = const { RefCell::new(None) };
    /// The release of a press a rocker took: it is not the page's either.
    static SWALLOW: Cell<u32> = const { Cell::new(0) };
    /// Alt + left's press and release given back to the page, which the hook lets through.
    static REPLAY: Cell<u8> = const { Cell::new(0) };
    /// The tab whose next context menu is not shown: a gesture was made in it.
    static NO_MENU: Cell<Option<ViewId>> = const { Cell::new(None) };
    static DRAW: RefCell<Draw> = RefCell::default();
}

/// The colour the overlay is see-through at; the trail is the accent (#ff7a1a), the label the
/// shell's surface (#1a1a1d) and text (#ececee).
const KEY: COLORREF = 0x00FF_00FF;
const ACCENT: COLORREF = 0x001A_7AFF;
const SURFACE: COLORREF = 0x001D_1A1A;
const TEXT: COLORREF = 0x00EE_ECEC;
const CLASS: &str = "RenegadeGestureTrail";

/// The engine's [`set_gestures`](renegade_engine::Engine::set_gestures): on the UI thread.
pub fn set(setup: GestureSetup) {
    if setup.on && HOOK.get().is_null() {
        // SAFETY: a hook for this thread only, whose procedure lives as long as the process.
        let hook =
            unsafe { SetWindowsHookExW(WH_MOUSE, Some(hook), null_mut(), GetCurrentThreadId()) };
        if hook.is_null() {
            warn!("mouse gestures: no mouse hook");
        }
        HOOK.set(hook);
    }
    SETUP.set(setup);
}

/// Esc in tab `view`: a gesture under way there is given up. True if there was one.
pub fn cancel(view: ViewId) -> bool {
    LIVE.with_borrow_mut(|live| match live.as_mut().filter(|l| l.view == view) {
        Some(live) if !live.cancelled => {
            live.cancelled = true;
            close_overlay(live);
            true
        }
        _ => false,
    })
}

/// Tab `view`'s context menu is about to open: false if a gesture was just made there.
pub fn menu_allowed(view: ViewId) -> bool {
    NO_MENU.take() != Some(view)
}

unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // HC_ACTION: the message is taken from the queue (not just looked at).
    if code == 0 {
        // SAFETY: WH_MOUSE gives a MOUSEHOOKSTRUCT, and a MOUSEHOOKSTRUCTEX for the wheel.
        let info = unsafe { &*(lparam as *const MOUSEHOOKSTRUCT) };
        let wheel = (wparam as u32 == WM_MOUSEWHEEL)
            .then(|| unsafe { (*(lparam as *const MOUSEHOOKSTRUCTEX)).mouseData });
        if mouse(wparam as u32, info, wheel) {
            return 1;
        }
    }
    // SAFETY: passes the message on, as every hook must.
    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}

fn key_down(key: u16) -> bool {
    // SAFETY: reads the keyboard state of this thread's messages.
    unsafe { GetKeyState(i32::from(key)) < 0 }
}

/// One mouse message: true if it is the gesture's, not the page's.
fn mouse(message: u32, info: &MOUSEHOOKSTRUCT, wheel: Option<u32>) -> bool {
    if REPLAY.get() > 0 && matches!(message, WM_LBUTTONDOWN | WM_LBUTTONUP) {
        REPLAY.set(REPLAY.get() - 1);
        return false;
    }
    if message != 0 && SWALLOW.get() == message {
        SWALLOW.set(0);
        return true;
    }
    let setup = SETUP.with_borrow(|s| (s.on, s.rocker, s.wheel, s.alt_left));
    let (on, rocker, wheel_tabs, alt_left) = setup;
    match message {
        WM_RBUTTONDOWN | WM_LBUTTONDOWN => {
            let right = message == WM_RBUTTONDOWN;
            if right {
                NO_MENU.set(None);
            }
            if !on {
                return false;
            }
            // Rockers: the other button clicked while one is held.
            let rocked = LIVE.with_borrow_mut(|live| match live.as_mut() {
                Some(live) if rocker && live.left == right => {
                    live.used = true;
                    Some(live.view)
                }
                _ => None,
            });
            let held_left = right && rocker && key_down(VK_LBUTTON);
            let view =
                rocked.or_else(|| held_left.then(|| tab_at(info.hwnd).map(|t| t.0)).flatten());
            if let Some(view) = view {
                let gesture = if right {
                    Gesture::RockerForward
                } else {
                    Gesture::RockerBack
                };
                crate::emit(EngineEvent::Gesture { view, gesture });
                SWALLOW.set(if right { WM_RBUTTONUP } else { WM_LBUTTONUP });
                return true;
            }
            let alt = !right && alt_left && key_down(VK_MENU);
            if !(right || alt) {
                return false;
            }
            let Some((view, host, zoom)) = tab_at(info.hwnd) else {
                return false;
            };
            // SAFETY: reads the DPI of a window of ours, and makes a point its client's.
            let dpi = unsafe { GetDpiForWindow(host) }.max(96);
            let mut client = info.pt;
            unsafe { ScreenToClient(host, &mut client) };
            let scale = f64::from(dpi) / 96.0 * f64::from(zoom.max(1)) / 100.0;
            let distance = SETUP.with_borrow(|s| s.distance) * dpi / 96;
            let live = Live {
                view,
                host,
                left: !right,
                stroke: Stroke::new((info.pt.x, info.pt.y)),
                distance: distance as i32,
                at: (
                    (f64::from(client.x) / scale) as i32,
                    (f64::from(client.y) / scale) as i32,
                ),
                points: vec![info.pt],
                used: false,
                cancelled: false,
                overlay: null_mut(),
            };
            // One whose release never came here (the window lost the mouse) is over.
            if let Some(mut old) = LIVE.replace(Some(live)) {
                close_overlay(&mut old);
            }
            alt
        }
        WM_MOUSEMOVE => {
            LIVE.with_borrow_mut(|live| {
                if let Some(live) = live.as_mut().filter(|l| !l.cancelled) {
                    live.points.push(info.pt);
                    live.stroke.add((info.pt.x, info.pt.y), live.distance);
                    if !live.stroke.moves().is_empty() {
                        show_overlay(live);
                    }
                }
            });
            false
        }
        WM_MOUSEWHEEL if wheel_tabs => LIVE.with_borrow_mut(|live| {
            let Some(live) = live.as_mut().filter(|l| !l.left) else {
                return false;
            };
            live.used = true;
            // The wheel's turn is the high word, signed: below zero is towards the user.
            let delta = (wheel.unwrap_or(0) >> 16) as u16 as i16;
            let gesture = Gesture::Wheel { down: delta < 0 };
            crate::emit(EngineEvent::Gesture {
                view: live.view,
                gesture,
            });
            true
        }),
        WM_RBUTTONUP | WM_LBUTTONUP => {
            let left = message == WM_LBUTTONUP;
            let ours = |l: &mut Option<Live>| l.take_if(|l| l.left == left);
            let Some(mut live) = LIVE.with_borrow_mut(ours) else {
                return false;
            };
            close_overlay(&mut live);
            let moves = live.stroke.moves().to_owned();
            if !moves.is_empty() || live.used || live.cancelled {
                NO_MENU.set(Some(live.view));
            }
            if !moves.is_empty() && !live.cancelled {
                let gesture = Gesture::Stroke {
                    moves: moves.clone(),
                    at: live.at,
                };
                crate::emit(EngineEvent::Gesture {
                    view: live.view,
                    gesture,
                });
            }
            if left && moves.is_empty() && !live.used && !live.cancelled {
                replay_click(info);
            }
            left
        }
        _ => false,
    }
}

/// The tab whose window `target` is in: its view, its window and its zoom.
fn tab_at(target: HWND) -> Option<(ViewId, HWND, u32)> {
    crate::with(|s| {
        s.tabs.iter().find_map(|tab| {
            let host = crate::win::hwnd(tab.browser.as_ref()?.host()?.window_handle());
            // SAFETY: compares windows; IsChild is true of any window inside `host`.
            let inside = host == target || unsafe { IsChild(host, target) } != 0;
            inside.then_some((tab.view, host, tab.zoom))
        })
    })
    .flatten()
}

/// A plain Alt + click (no stroke): the page gets the press and release it did not see.
fn replay_click(info: &MOUSEHOOKSTRUCT) {
    let mut point = info.pt;
    // SAFETY: posts mouse messages to the window they were meant for, in its client pixels.
    unsafe {
        ScreenToClient(info.hwnd, &mut point);
        let at = ((point.y as u16 as isize) << 16) | point.x as u16 as isize;
        REPLAY.set(2);
        // MK_LBUTTON: the left button is down.
        PostMessageW(info.hwnd, WM_LBUTTONDOWN, 1, at);
        PostMessageW(info.hwnd, WM_LBUTTONUP, 0, at);
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The trail and the label over the tab, made on the stroke's first move.
fn show_overlay(live: &mut Live) {
    let mut rect = RECT::default();
    // SAFETY: reads a window of ours.
    unsafe { GetWindowRect(live.host, &mut rect) };
    if live.overlay.is_null() {
        live.overlay = make_overlay(live.host);
    }
    let (moves, trail) = (live.stroke.moves(), SETUP.with_borrow(|s| s.trail));
    let name = SETUP.with_borrow(|s| (s.names.iter()).find(|n| n.0 == moves).map(|n| n.1.clone()));
    let arrows: String = moves
        .chars()
        .map(|c| match c {
            'U' => '↑',
            'D' => '↓',
            'L' => '←',
            _ => '→',
        })
        .collect();
    DRAW.with_borrow_mut(|draw| {
        draw.trail = match trail {
            true => (live.points.iter())
                .map(|p| POINT {
                    x: p.x - rect.left,
                    y: p.y - rect.top,
                })
                .collect(),
            false => live
                .points
                .last()
                .map(|p| POINT {
                    x: p.x - rect.left,
                    y: p.y - rect.top,
                })
                .into_iter()
                .collect(),
        };
        draw.label = name.map_or(arrows.clone(), |name| format!("{arrows}  {name}"));
        // SAFETY: reads the DPI of a window of ours.
        draw.scale = f64::from(unsafe { GetDpiForWindow(live.host) }.max(96)) / 96.0;
    });
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    // SAFETY: places and repaints the overlay we made, on this thread.
    unsafe {
        SetWindowPos(
            live.overlay,
            null_mut(),
            rect.left,
            rect.top,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        InvalidateRect(live.overlay, std::ptr::null(), 0);
        UpdateWindow(live.overlay);
    }
}

fn close_overlay(live: &mut Live) {
    if !live.overlay.is_null() {
        // SAFETY: the overlay is ours, made on this thread.
        unsafe { DestroyWindow(live.overlay) };
        live.overlay = null_mut();
    }
}

/// A see-through window owned by the tab's top-level window, so it stays above the tab, that
/// never takes a click or the keyboard. ponytail: a window per gesture; one kept per window if
/// making it ever shows.
fn make_overlay(host: HWND) -> HWND {
    let class = wide(CLASS);
    // SAFETY: registers our class once (later calls fail harmlessly) and makes a window of it.
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(overlay_proc),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let overlay = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            GetAncestor(host, GA_ROOT),
            null_mut(),
            instance,
            std::ptr::null(),
        );
        // Faint: the key colour is see-through, the rest at 70%.
        SetLayeredWindowAttributes(overlay, KEY, 180, LWA_COLORKEY | LWA_ALPHA);
        overlay
    }
}

unsafe extern "system" fn overlay_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            DRAW.with_borrow(|draw| paint(hwnd, draw));
            0
        }
        WM_ERASEBKGND => 1,
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        // SAFETY: the default for everything else.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn paint(hwnd: HWND, draw: &Draw) {
    let px = |dip: f64| (dip * draw.scale).round() as i32;
    // SAFETY: paints our own window between BeginPaint and EndPaint, freeing what it makes.
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut area = RECT::default();
        GetClientRect(hwnd, &mut area);
        let key = CreateSolidBrush(KEY);
        FillRect(dc, &area, key);
        DeleteObject(key);
        if draw.trail.len() > 1 {
            let pen = CreatePen(PS_SOLID, px(3.0), ACCENT);
            let old = SelectObject(dc, pen);
            Polyline(dc, draw.trail.as_ptr(), draw.trail.len() as i32);
            SelectObject(dc, old);
            DeleteObject(pen);
        }
        if let Some(at) = draw.trail.last() {
            let font = CreateFontW(
                -px(13.0),
                0,
                0,
                0,
                500,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                wide("Segoe UI").as_ptr(),
            );
            let old = SelectObject(dc, font);
            let text: Vec<u16> = draw.label.encode_utf16().collect();
            let mut size = SIZE::default();
            GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32, &mut size);
            let (pad, gap) = (px(6.0), px(16.0));
            let mut label = RECT {
                left: at.x + gap,
                top: at.y + gap,
                right: at.x + gap + size.cx + 2 * pad,
                bottom: at.y + gap + size.cy + 2 * pad,
            };
            let surface = CreateSolidBrush(SURFACE);
            FillRect(dc, &label, surface);
            DeleteObject(surface);
            label.left += pad;
            label.top += pad;
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, TEXT);
            DrawTextW(
                dc,
                text.as_ptr(),
                text.len() as i32,
                &mut label,
                DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(dc, old);
            DeleteObject(font);
        }
        EndPaint(hwnd, &ps);
    }
}
