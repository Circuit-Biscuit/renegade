# S9: Several windows, and a tab moved between them

> M10 spike, for the owner's request of 2026-11-28 (multiple windows, dragging a tab out). Code: [`spikes/src/s9.rs`](../../spikes/src/s9.rs). Run: `cargo run -- --spike=s9 [--no-close-a]` from `spikes/`.
> Checked on Windows 11 x64 with `cef` `156.7.0+156.0.31` (CEF 156.0.31, Chromium 156), two displays (2560×1440 at scale 1.5, 1920×1080 at scale 1), November 2026.

## Result

**Works.** Several top-level Views windows, each with its own Alloy shell view, live side by side in one process. A tab's browser (a Chrome style browser in a native child window, D16) moves from one window to another with Win32 `SetParent` and keeps running: **no reload**, same page, same script state, same typed text. Chrome's own UI around the tab follows it to the new window. Nothing in CEF had to be told.

## What was tried

Windows A and B, each a `window_create_top_level` window holding one Alloy style `BrowserView` (the shell), like the app. One tab `t1`: `browser_host_create_browser` with `WindowInfo::set_as_child(A)` and `runtime_style: CHROME`, on a page that shows a random id and a counter ticking every 250 ms. Then, on timers:

| Step | What | Result |
|---|---|---|
| Move | `SetParent(tab window, B)`, `SetWindowPos` into B's client area, `BrowserHost::was_resized` | Same page id, counter went on, no load start, `visibilityState` "visible". `BrowserHost::window_handle` is the same handle, its parent and root are now B |
| Focus | `Window::activate` (B), `SetForegroundWindow`, `BrowserHost::set_focus(1)`, focus an `<input>` from script | Win32 focus in the tab's window; `document.hasFocus()` true; real keyboard input (`SendInput`) and posted `WM_CHAR` both typed into the field |
| Without focus | A tab moved without `set_focus` | Win32 focus stays on the window it moved into; the page reports no focus. The app must focus the tab it shows |
| Page full screen | `requestFullscreen` (DevTools `Runtime.evaluate` with `userGesture`) | `on_fullscreen_mode_change` fires; the tab's window is resized to the screen, still a child of B, as in one window (S6 "Everyday basics"). Chrome's "Press Esc to exit full screen" bubble is a window **owned by B**. `exit_fullscreen` puts it back |
| Close the first window | `Window::close` on A while the tab lives in B | The tab lives on; A's shell closes alone |
| Third window, second tab | Window C opened later; `t1` moved B → C; `t2` made in B, moved to C | Both run in C, each untouched |
| Other display | C moved onto the 1.0 display (`Window::set_bounds`), tabs placed again | Both tabs report `devicePixelRatio` 1 and the new size; they draw sharp. Placement must use the new window's scale (`Window::display().device_scale_factor()`), as the engine already does on every move |
| Find | `execute_chrome_command(IDC_FIND)` on `t2` after its move | Chrome's find bar at the top right of the tab, in C |
| JavaScript dialog | `alert` in `t1` after two moves | Chrome's tab-modal dialog over the tab, in C |
| "Leave site?" | `onbeforeunload` in `t2`, then `close_browser(0)` | Chrome's dialog is a window **owned by C**, where the tab is, not by B, where it was made |

Pictures (`target/shots/` of `spikes/`, Windows Graphics Capture of the window): the dialog and the find bar over moved tabs in C.

## What this means for the build

- **One process, several windows.** Each window is a Views top-level with its own Alloy shell on the shell's context; tabs are native children of exactly one window at a time. Nothing in the engine is per process that has to become per window except our own bookkeeping: the engine's state holds one `window` and one `shell` today.
- **Moving a tab** is `SetParent`, place it in the new window (client DIP × the new window's scale), raise it above the shell's input window (`win::raise`), and focus it if it shows. The tab keeps its persona's request context; nothing about it is per window in CEF.
- **Focus** (S6) is per window: the "focused view on return" and "last focus" the engine keeps for the window become per window.
- **Chrome's own UI** (full-screen bubble, "Leave site?", dialogs, find bar) follows the tab without help.
- **Popups of ours** are app-level, not engine-level: links that open a new window already become tabs through `on_before_popup` (the engine refuses Chrome's window). DevTools ("Inspect") is a window of its own, owned by no window of ours; unaffected.

## Not checked (⚠)

- ⚠ **Owned windows of ours** (the address bar's list, the persona switcher, an extension's popup): they are frameless Views windows owned by the window through `WindowDelegate::parent_window`, fixed when created. Not tried: changing an owned window's owner. The build makes them per window (or closes and re-creates them in the window that asks), so nothing depends on it.
- ⚠ **Split view** (two tabs shown at once) was not tried as such; each of its tabs is an ordinary tab window, and two tabs in one window moved independently above.
- **Dragging** a tab out of the shell: checked with slice 3, see "Found in slice 3" below.
- ⚠ A display with a scale **above** the window's first one (only 1.5 → 1 was tried).
- The step "`BrowserHost::was_resized` after the move" was always done; not tried without it.

## Found in slice 3: dragging a tab out

Checked in the app itself (debug build, the same machine; display 3840×2160 at scale 1.5), with a real mouse drag: Win32 `SetCursorPos` steps and `mouse_event` down and up, from a script that read the shell over DevTools (`--remote-debugging-port`).

- **The release outside the window reaches the shell.** The shell drags with pointer events and captures the pointer after 5 px (D135). Let go 300 DIP right of the window, the shell got `pointerup` with `clientX` 1853 in a 1386 DIP wide viewport, `screenX`/`screenY` in DIP, then `lostpointercapture`. HTML drag and drop was not needed, nor tried.
- **The window under a screen point**: `display_convert_screen_point_to_pixels`, then Win32 `WindowFromPoint` and `GetAncestor(GA_ROOT)`, compared with each Views window's `window_handle`. A drop at the middle of the second window found it; the tab moved there.
- **A new window asked for past the display's edge is moved onto it** by Views or Windows: asked at x 1518 DIP with a 1400 DIP width on a 2560 DIP wide display, it opened at 1160, flush with the right edge; its y was as asked.
- The shell's viewport starts about 30 DIP below the window's top (`outerHeight` 900, `innerHeight` 863): what a script drives by screen position must add it.
- ⚠ Not tried: a drop on a second display with another scale, and a drop with a covered or minimized Renegade window under the point (`WindowFromPoint` sees only visible windows, which is what a drop wants).

## Surprises

1. None in CEF. The traps are our own: the engine assumes one window (its `State::window`, `shell`, the focus bookkeeping, `can_close` closing every tab, the last tab closing the window).
2. Typing with `SendInput` only works while the process has the foreground; `SetForegroundWindow` is refused a few seconds after start if someone uses the machine. The check posts `WM_CHAR` too, which needs no foreground.

## API names used

`window_create_top_level`, `browser_view_create` (Alloy shell), `browser_host_create_browser`, `WindowInfo::set_as_child`, `BrowserHost::window_handle`, `BrowserHost::was_resized`, `BrowserHost::set_focus`, `BrowserHost::exit_fullscreen`, `BrowserHost::execute_chrome_command` (with `cef_id_for_command_id_name`), `BrowserHost::execute_dev_tools_method`, `BrowserHost::close_browser`, `Window::activate`, `Window::set_bounds`, `Window::display`, `Display::device_scale_factor`, `DisplayHandler::on_fullscreen_mode_change`; Win32 `SetParent`, `SetWindowPos`, `GetParent`, `GetAncestor(GA_ROOT)`, `GetFocus`, `SetForegroundWindow`, `SendInput`, `PostMessageW(WM_CHAR)`, `EnumWindows`, `EnumChildWindows`, `GetWindow(GW_OWNER)`.
