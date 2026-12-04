//! S9: several windows, and a tab moved between them without reloading (multiple windows,
//! M10). Two top-level Views windows, each with an Alloy "shell" view filling it, like the app
//! (D16). One Chrome style tab as a native child window of window A. Then, on a timer:
//!
//!   1. report the tab (page id, a counter, focus, visibility, DPI) in A
//!   2. move its native window into B (`SetParent`) and place it there
//!   3. report again: same page id and the counter went on = no reload
//!   4. focus: activate B, give the tab focus, type with real input (`SendInput`)
//!   5. a JavaScript dialog: where its window goes
//!   6. page full screen in B
//!   7. close window A: the tab must live on in B
//!   8. a new window C: the tab moved there, and a second tab made in B moved there too
//!   9. close everything
//!
//! `--no-close-a` skips step 7. Output lines start with `[s9]`.

use crate::{Pane, Spike, after, arg, cs, open_window, us, windows as open_windows};
use cef::*;
use std::cell::RefCell;
use windows::Win32::{
    Foundation::{HWND, LPARAM, RECT},
    UI::{
        Input::KeyboardAndMouse::{
            GetFocus, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT,
            KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY,
        },
        WindowsAndMessaging::{
            EnumWindows, GA_ROOT, GW_OWNER, GetAncestor, GetClassNameW, GetClientRect,
            GetForegroundWindow, GetParent, GetWindow, GetWindowRect, GetWindowThreadProcessId,
            HWND_TOP, IsWindowVisible, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetForegroundWindow,
            SetParent, SetWindowPos,
        },
    },
};
use windows::core::BOOL;

const TOP: i32 = 80; // pixels left to the "shell" above the tab

const PAGE: &str = "data:text/html,<title>s9</title><body style='font:20px sans-serif'>\
<p id=p></p><input id=i placeholder='type here'><script>\
const id=Math.random().toString(36).slice(2,8);let n=0;\
setInterval(()=>{n++;document.getElementById('p').textContent=id+' '+n},250);\
console.log('SPIKE page loaded '+id);</script></body>";

const STATE_JS: &str = "console.log('SPIKE state page='+id+' n='+n+' focus='+document.hasFocus()\
+' vis='+document.visibilityState+' dpr='+devicePixelRatio+' size='+innerWidth+'x'+innerHeight\
+' input='+JSON.stringify(document.getElementById('i').value)+' active='+(document.activeElement&&document.activeElement.id))";

thread_local! {
    static TABS: RefCell<Vec<(String, Browser)>> = const { RefCell::new(Vec::new()) };
}

fn hwnd(h: sys::HWND) -> HWND {
    HWND(h.0.cast())
}

fn win(tag: &str) -> Option<Window> {
    open_windows()
        .into_iter()
        .find(|w| w.is_closed() == 0 && us(&w.title()).ends_with(tag))
}

fn tab(tag: &str) -> Option<Browser> {
    TABS.with(|t| {
        t.borrow()
            .iter()
            .find(|(n, _)| n == tag)
            .map(|(_, b)| b.clone())
    })
}

fn client_rect(window: &Window) -> RECT {
    let mut r = RECT::default();
    // SAFETY: plain query on our own window.
    let _ = unsafe { GetClientRect(hwnd(window.window_handle()), &mut r) };
    r
}

fn place(browser: &Browser, window: &Window) {
    let r = client_rect(window);
    let child = hwnd(browser.host().unwrap().window_handle());
    // SAFETY: positioning a child window of our own.
    let _ = unsafe {
        SetWindowPos(
            child,
            Some(HWND_TOP),
            0,
            TOP,
            r.right,
            r.bottom - TOP,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
    };
}

fn report(step: &str, tag: &str) {
    let Some(browser) = tab(tag) else {
        println!("[s9] {step}: tab {tag} gone");
        return;
    };
    let host = browser.host().unwrap();
    let child = hwnd(host.window_handle());
    // SAFETY: plain queries on windows of our own process.
    let (parent, root, focus, fg) = unsafe {
        (
            GetParent(child).map(|p| p.0 as usize).unwrap_or(0),
            GetAncestor(child, GA_ROOT).0 as usize,
            GetFocus().0 as usize,
            GetForegroundWindow().0 as usize,
        )
    };
    let names: Vec<String> = open_windows()
        .iter()
        .filter(|w| w.is_closed() == 0)
        .map(|w| format!("{}={:#x}", us(&w.title()), w.window_handle().0 as usize))
        .collect();
    println!(
        "[s9] {step}: tab {tag} hwnd={:#x} parent={parent:#x} root={root:#x} win32focus={focus:#x} foreground={fg:#x} windows=[{}] url={}",
        child.0 as usize,
        names.join(", "),
        browser
            .main_frame()
            .map(|f| us(&f.url()))
            .unwrap_or_default()
            .chars()
            .take(30)
            .collect::<String>()
    );
    if let Some(frame) = browser.main_frame() {
        frame.execute_java_script(
            Some(&cs(&format!(
                "{STATE_JS};console.log('SPIKE  ^ at {step}')"
            ))),
            None,
            0,
        );
    }
}

/// Every visible top-level window of this process: where Chrome put its own windows.
fn top_levels(step: &str) {
    unsafe extern "system" fn each(h: HWND, _: LPARAM) -> BOOL {
        // SAFETY: plain queries on a window handle Windows gave us.
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid == std::process::id() && IsWindowVisible(h).as_bool() {
                let mut name = [0u16; 64];
                let len = GetClassNameW(h, &mut name) as usize;
                let mut r = RECT::default();
                let _ = GetWindowRect(h, &mut r);
                let owner = GetWindow(h, GW_OWNER).map(|o| o.0 as usize).unwrap_or(0);
                println!(
                    "[s9]   top-level {:#x} class={} owner={owner:#x} rect={},{} {}x{}",
                    h.0 as usize,
                    String::from_utf16_lossy(&name[..len]),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top
                );
            }
        }
        BOOL(1)
    }
    println!("[s9] {step}: visible top-level windows of this process:");
    // SAFETY: the callback only queries.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(0)) };
}

fn devtools_eval(browser: &Browser, expression: &str) {
    let mut params = dictionary_value_create();
    if let Some(p) = params.as_mut() {
        p.set_string(Some(&cs("expression")), Some(&cs(expression)));
        p.set_bool(Some(&cs("userGesture")), 1);
    }
    let sent = browser.host().unwrap().execute_dev_tools_method(
        0,
        Some(&cs("Runtime.evaluate")),
        params.as_mut(),
    );
    println!("[s9] DevTools Runtime.evaluate sent={sent}: {expression}");
}

fn type_text(text: &str) {
    let inputs: Vec<INPUT> = text
        .bytes()
        .flat_map(|c| {
            let vk = VIRTUAL_KEY(c.to_ascii_uppercase() as u16);
            [KEYBD_EVENT_FLAGS(0), KEYEVENTF_KEYUP].map(|flags| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        dwFlags: flags,
                        ..Default::default()
                    },
                },
            })
        })
        .collect();
    // SAFETY: well-formed keyboard input.
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    println!("[s9] SendInput {text:?}: {sent} events");
}

fn create_tab(tag: &str, window: &Window) {
    let r = client_rect(window);
    let info = WindowInfo {
        runtime_style: RuntimeStyle::CHROME,
        ..Default::default()
    }
    .set_as_child(
        window.window_handle(),
        &Rect {
            x: 0,
            y: TOP,
            width: r.right,
            height: r.bottom - TOP,
        },
    );
    let mut client = crate::SpikeClient::new(Spike::S9, tag.to_owned());
    let ok = browser_host_create_browser(
        Some(&info),
        Some(&mut client),
        Some(&cs(PAGE)),
        Some(&BrowserSettings::default()),
        None,
        None,
    );
    println!("[s9] create {tag} in {}: {ok}", us(&window.title()));
}

fn shell(title: &str, color: &str) {
    let mut pane = Pane::new(
        &format!("shell-{title}"),
        &format!(
            "data:text/html,<body style='background:{color};color:white;font:20px sans-serif'>shell {title}</body>"
        ),
    );
    pane.style = RuntimeStyle::ALLOY;
    open_window(&format!("S9 window {title}"), Spike::S9, vec![pane]);
}

/// Move `tag`'s native window into `to`.
fn move_tab(tag: &str, to: &str) {
    let (Some(browser), Some(window)) = (tab(tag), win(to)) else {
        println!("[s9] move {tag} to {to}: missing");
        return;
    };
    let host = browser.host().unwrap();
    // SAFETY: reparenting a child window of our own into another top-level window of ours.
    let old = unsafe {
        SetParent(
            hwnd(host.window_handle()),
            Some(hwnd(window.window_handle())),
        )
    };
    println!(
        "[s9] SetParent {tag} -> {to}: old parent {:?}",
        old.map(|h| h.0 as usize)
    );
    place(&browser, &window);
    host.was_resized();
}

pub fn start() {
    let display_count = display_get_count();
    let mut displays = vec![None; display_count];
    display_get_alls(Some(&mut displays));
    for d in displays.into_iter().flatten() {
        let b = d.bounds();
        println!(
            "[s9] display {}x{} at {},{} scale {}",
            b.width,
            b.height,
            b.x,
            b.y,
            d.device_scale_factor()
        );
    }
    shell("A", "%23333");
    shell("B", "%23533");
    after(1500, || {
        let a = win("A").expect("window A");
        if let Some(b) = win("B") {
            // Side by side, B to the right of A.
            let ab = a.bounds();
            b.set_bounds(Some(&Rect {
                x: ab.x + ab.width / 2,
                y: ab.y + 60,
                ..ab
            }));
        }
        create_tab("t1", &a);
    });
}

pub fn on_created(browser: &Browser, tag: &str) {
    if !tag.starts_with('t') {
        return;
    }
    TABS.with(|t| t.borrow_mut().push((tag.to_owned(), browser.clone())));
    if tag != "t1" {
        return;
    }
    // Place after CEF has shown it (S6: it fills the window first).
    let b = browser.clone();
    after(300, move || place(&b, &win("A").unwrap()));
    after(3000, || report("1 before the move, in A", "t1"));
    // 2 and 4: the move, then focus and typing at once, while this process still has the
    // foreground (it loses it a few seconds after start when someone uses the machine).
    after(4000, || {
        move_tab("t1", "B");
        let b = win("B").unwrap();
        b.activate();
        // SAFETY: plain call; refused if this process is not in the foreground.
        let ok = unsafe { SetForegroundWindow(hwnd(b.window_handle())) }.as_bool();
        println!("[s9] SetForegroundWindow(B) = {ok}");
        let browser = tab("t1").unwrap();
        browser.host().unwrap().set_focus(1);
        if let Some(f) = browser.main_frame() {
            f.execute_java_script(Some(&cs("document.getElementById('i').focus()")), None, 0);
        }
    });
    after(4100, || report("2 just after the move", "t1"));
    after(4400, || type_text("moved"));
    after(4700, || post_chars("p"));
    after(5200, || report("4 after typing", "t1"));
    after(6000, || report("3 two seconds after the move", "t1"));
    // 6: page full screen.
    after(6500, || {
        devtools_eval(
            &tab("t1").unwrap(),
            "document.documentElement.requestFullscreen().then(()=>console.log('SPIKE fullscreen on'),e=>console.log('SPIKE fullscreen refused '+e))",
        )
    });
    after(7500, || {
        report("6 in full screen", "t1");
        top_levels("6 in full screen");
    });
    after(8000, || {
        tab("t1").unwrap().host().unwrap().exit_fullscreen(1)
    });
    after(8500, || report("6 full screen left", "t1"));
    // 7: close window A, the tab's first parent.
    after(9000, || {
        if arg("no-close-a").is_none() {
            println!("[s9] closing window A");
            win("A").unwrap().close();
        }
    });
    after(11000, || report("7 A closed", "t1"));
    // 8: a new window C, the tab moved there, and a new tab made in B moved to C too.
    after(11500, || shell("C", "%23353"));
    after(13000, || {
        move_tab("t1", "C");
        create_tab("t2", &win("B").unwrap());
    });
    after(14000, || report("8 in C", "t1"));
    after(15000, || {
        move_tab("t2", "C");
        top_levels("8 both in C");
    });
    after(15500, || report("8 t2 in C", "t2"));
    // 9: C onto the other display, if there is one with another scale.
    after(16000, || {
        let mut displays = vec![None; display_get_count()];
        display_get_alls(Some(&mut displays));
        let c = win("C").unwrap();
        let here = c.display().map(|d| d.device_scale_factor());
        let other = displays
            .into_iter()
            .flatten()
            .find(|d| Some(d.device_scale_factor()) != here);
        match other {
            Some(d) => {
                let a = d.work_area();
                c.set_bounds(Some(&Rect {
                    x: a.x + 20,
                    y: a.y + 20,
                    width: 1200,
                    height: 800,
                }));
                println!(
                    "[s9] C moved to the display with scale {}",
                    d.device_scale_factor()
                );
                place(&tab("t1").unwrap(), &c);
                place(&tab("t2").unwrap(), &c);
            }
            None => println!("[s9] no display with another scale: DPI change not checked"),
        }
    });
    after(18000, || {
        report("9 t1 after the display change", "t1");
        report("9 t2 after the display change", "t2");
        shot("C", "s9-c-other-display");
    });
    // 10: Chrome's own UI around a moved tab: the find bar, "Leave site?", a dialog.
    after(19000, || {
        devtools_eval(
            &tab("t2").unwrap(),
            "onbeforeunload=e=>{e.preventDefault();return ''}",
        );
        // SAFETY: a libcef export the binding lacks; the name is a valid C string.
        let find = unsafe { cef_id_for_command_id_name(c"IDC_FIND".as_ptr()) };
        tab("t2")
            .unwrap()
            .host()
            .unwrap()
            .execute_chrome_command(find, WindowOpenDisposition::CURRENT_TAB);
        println!("[s9] IDC_FIND ({find}) sent to t2");
    });
    after(20000, || {
        all_windows("10 find bar in t2");
        shot("C", "s9-find");
    });
    after(20500, || {
        place(&tab("t1").unwrap(), &win("C").unwrap());
        devtools_eval(&tab("t1").unwrap(), "setTimeout(()=>alert('s9 dialog'),10)");
    });
    after(21500, || {
        all_windows("10 alert in t1");
        shot("C", "s9-dialog");
    });
    after(22500, || {
        place(&tab("t2").unwrap(), &win("C").unwrap());
        tab("t2").unwrap().host().unwrap().close_browser(0);
    });
    after(23500, || {
        all_windows("10 Leave site? for t2");
        shot("C", "s9-leave");
    });
    // 11: close.
    after(26000, || {
        for (_, b) in TABS.with(|t| t.borrow().clone()) {
            b.host().unwrap().close_browser(1);
        }
        crate::close_windows();
    });
}

unsafe extern "C" {
    fn cef_id_for_command_id_name(name: *const std::ffi::c_char) -> i32;
}

fn shot(window: &str, name: &str) {
    let Some(w) = win(window) else { return };
    let h = crate::winshot::hwnd_of_window(&w);
    let path = std::env::current_dir()
        .unwrap()
        .join("target/shots")
        .join(format!("{name}.png"));
    std::thread::spawn(move || {
        println!(
            "[s9] picture {}: {:?}",
            path.display(),
            crate::winshot::save(h, &path)
        )
    });
}

/// Characters posted to the window with Win32 focus: reaches the page without the foreground.
fn post_chars(text: &str) {
    use windows::Win32::{
        Foundation::WPARAM,
        UI::WindowsAndMessaging::{PostMessageW, WM_CHAR},
    };
    // SAFETY: posting to a window of our own thread.
    unsafe {
        let focus = GetFocus();
        for c in text.chars() {
            let _ = PostMessageW(Some(focus), WM_CHAR, WPARAM(c as usize), LPARAM(1));
        }
        println!("[s9] posted {text:?} to {:#x}", focus.0 as usize);
    }
}

/// Every window of this process, top-level (shown or not) and the children of each.
fn all_windows(step: &str) {
    unsafe extern "system" fn child(h: HWND, depth: LPARAM) -> BOOL {
        // SAFETY: plain queries on a window handle Windows gave us.
        unsafe { describe(h, depth.0 as usize) };
        BOOL(1)
    }
    unsafe extern "system" fn each(h: HWND, _: LPARAM) -> BOOL {
        // SAFETY: plain queries on a window handle Windows gave us.
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid == std::process::id() {
                describe(h, 0);
                let _ = windows::Win32::UI::WindowsAndMessaging::EnumChildWindows(
                    Some(h),
                    Some(child),
                    LPARAM(1),
                );
            }
        }
        BOOL(1)
    }
    unsafe fn describe(h: HWND, depth: usize) {
        // SAFETY: plain queries.
        unsafe {
            let mut name = [0u16; 64];
            let len = GetClassNameW(h, &mut name) as usize;
            let mut r = RECT::default();
            let _ = GetWindowRect(h, &mut r);
            let owner = GetWindow(h, GW_OWNER).map(|o| o.0 as usize).unwrap_or(0);
            let parent = GetParent(h).map(|o| o.0 as usize).unwrap_or(0);
            println!(
                "[s9]   {}{:#x} {} visible={} owner={owner:#x} parent={parent:#x} rect={},{} {}x{}",
                "  ".repeat(depth),
                h.0 as usize,
                String::from_utf16_lossy(&name[..len]),
                IsWindowVisible(h).as_bool(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top
            );
        }
    }
    println!("[s9] {step}: every window of this process:");
    // SAFETY: the callbacks only query.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(0)) };
}

pub fn on_fullscreen(tag: &str, on: bool) {
    let Some(browser) = tab(tag) else { return };
    let child = hwnd(browser.host().unwrap().window_handle());
    let mut r = RECT::default();
    // SAFETY: plain queries on our own window.
    let parent = unsafe {
        let _ = GetWindowRect(child, &mut r);
        GetParent(child).map(|p| p.0 as usize).unwrap_or(0)
    };
    println!(
        "[s9] on_fullscreen_mode_change {tag} {on}: tab window {},{} {}x{} parent={parent:#x}",
        r.left,
        r.top,
        r.right - r.left,
        r.bottom - r.top
    );
}
