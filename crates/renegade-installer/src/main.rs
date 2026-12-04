//! Renegade's installer (D170): one borderless window, drawn as a page on Windows' WebView2,
//! in front of the Inno setup it carries (`payload`), which it runs silently. Inno keeps doing
//! the install itself: per user, the registry (D166), the shortcuts, the uninstaller.
//!
//! `--preview` (or `--preview=options|progress|done|error`) shows the window without a payload
//! and installs nothing: progress is simulated, Launch and the default-browser button do nothing.
//! `--dir=<folder>` sets the install folder (the Options pane can still change it); `--install`
//! starts installing at once, without a desktop shortcut.

#![cfg_attr(not(test), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

mod payload;

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::windows::WindowBuilderExtWindows;
use tao::window::WindowBuilder;
use wry::{WebContext, WebViewBuilder};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const UNINSTALL_KEY: &str =
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Renegade_is1";

enum Msg {
    Ipc(String),
    Progress(f64),
    Done,
    Failed(String),
}

fn main() {
    let preview = std::env::args().find_map(|a| {
        a.strip_prefix("--preview")
            .map(|s| s.trim_start_matches('=').to_string())
    });
    let exe = std::env::current_exe().unwrap_or_default();
    let found = match preview {
        Some(_) => None,
        None => match File::open(&exe).and_then(|mut f| payload::find(&mut f)) {
            Ok(Some(p)) => Some(p),
            _ => {
                message("This copy of Renegade's installer carries no setup. Download it again.");
                return;
            }
        },
    };
    let chosen = std::env::args().find_map(|a| a.strip_prefix("--dir=").map(PathBuf::from));
    let mut dir = match (chosen, &preview) {
        (Some(dir), _) => dir,
        // No real path in screenshots.
        (None, Some(_)) => PathBuf::from(r"C:\Users\you\AppData\Local\Programs\Renegade"),
        (None, None) => installed_dir().unwrap_or_else(default_dir),
    };

    let event_loop = EventLoopBuilder::<Msg>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let window = match WindowBuilder::new()
        .with_title("Install Renegade")
        .with_decorations(false)
        .with_undecorated_shadow(true)
        .with_resizable(false)
        .with_inner_size(LogicalSize::new(760.0, 480.0))
        .with_visible(false)
        .build(&event_loop)
    {
        Ok(w) => w,
        Err(_) => return classic(&exe, found.as_ref()),
    };
    if let Some(monitor) = window.current_monitor() {
        let (m, s) = (monitor.size(), window.outer_size());
        let p = monitor.position();
        window.set_outer_position(tao::dpi::PhysicalPosition::new(
            p.x + (m.width as i32 - s.width as i32) / 2,
            p.y + (m.height as i32 - s.height as i32) / 2,
        ));
    }

    let state = format!(
        "{{version:{},dir:{},isDefault:{},screen:{}}}",
        js(VERSION),
        js(&dir.to_string_lossy()),
        preview.is_none() && is_default(),
        js(preview.as_deref().unwrap_or("welcome")),
    );
    let html = include_str!("page.html")
        .replace("/*BASE*/", include_str!("../../../ui/base.css"))
        .replace("<!--LOGO-->", include_str!("../../../ui/logo.svg"))
        .replace("/*STATE*/", &state);
    let mut context = WebContext::new(Some(std::env::temp_dir().join("renegade-installer")));
    let ipc = proxy.clone();
    let webview = match WebViewBuilder::new_with_web_context(&mut context)
        .with_html(html)
        .with_background_color((19, 19, 21, 255))
        .with_ipc_handler(move |req| {
            let _ = ipc.send_event(Msg::Ipc(req.body().clone()));
        })
        .build(&window)
    {
        Ok(w) => w,
        // No WebView2 (an old Windows 10 without Edge's runtime): Inno's own wizard instead.
        Err(_) => return classic(&exe, found.as_ref()),
    };
    window.set_visible(true);
    if std::env::args().any(|a| a == "--install") {
        let _ = proxy.send_event(Msg::Ipc("install:0".into()));
    }

    let mut installing = false;
    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        let script = |s: String| {
            let _ = webview.evaluate_script(&s);
        };
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } if !installing => *flow = ControlFlow::Exit,
            Event::UserEvent(Msg::Progress(p)) => script(format!("progress({p})")),
            Event::UserEvent(Msg::Done) => {
                installing = false;
                script("show('done')".into());
            }
            Event::UserEvent(Msg::Failed(why)) => {
                installing = false;
                script(format!("failed({})", js(&why)));
            }
            Event::UserEvent(Msg::Ipc(m)) => match m.as_str() {
                "drag" => {
                    let _ = window.drag_window();
                }
                "minimize" => window.set_minimized(true),
                "close" if !installing => *flow = ControlFlow::Exit,
                "browse" => {
                    if let Some(picked) = rfd::FileDialog::new()
                        .set_title("Install Renegade in")
                        .set_directory(dir.parent().unwrap_or(&dir))
                        .set_parent(&window)
                        .pick_folder()
                    {
                        dir = if picked.file_name().is_some_and(|n| n == "Renegade") {
                            picked
                        } else {
                            picked.join("Renegade")
                        };
                        script(format!("setDir({})", js(&dir.to_string_lossy())));
                    }
                }
                "install:1" | "install:0" if !installing => {
                    installing = true;
                    let desktop = m == "install:1";
                    let (exe, dir, proxy) = (exe.clone(), dir.clone(), proxy.clone());
                    let found = found.as_ref().map(|p| (p.offset, p.len, p.installed));
                    thread::spawn(move || match found {
                        Some(p) => install(&exe, p, &dir, desktop, &proxy),
                        None => simulate(&proxy),
                    });
                }
                "licence" => {
                    let _ = Command::new("explorer")
                        .arg("https://github.com/Circuit-Biscuit/renegade/blob/main/LICENSE")
                        .spawn();
                }
                "launch" => {
                    if found.is_some() {
                        let _ = Command::new(dir.join("renegade.exe"))
                            .current_dir(&dir)
                            .spawn();
                    }
                    *flow = ControlFlow::Exit;
                }
                // Windows lets only the user pick the default browser (D166): its page for Renegade.
                "default" if found.is_some() => {
                    let _ = Command::new("explorer")
                        .arg("ms-settings:defaultapps?registeredAppUser=Renegade")
                        .spawn();
                }
                _ => {}
            },
            _ => {}
        }
    });
}

/// Extracts the setup, runs it silently, and reports progress: the bytes of the new version's
/// folder against the installed size the trailer gives. A reinstall of the same version starts
/// full, so its bar jumps to the end; the setup's exit says when it is done.
fn install(
    exe: &Path,
    (offset, len, installed): (u64, u64, u64),
    dir: &Path,
    desktop: bool,
    proxy: &EventLoopProxy<Msg>,
) {
    let temp = std::env::temp_dir();
    let setup = temp.join(format!(
        "renegade-{VERSION}-setup-{}.exe",
        std::process::id()
    ));
    let log = temp.join(format!("renegade-{VERSION}-setup.log"));
    let _ = proxy.send_event(Msg::Progress(0.0));
    let extracted = (|| -> io::Result<()> {
        let mut from = File::open(exe)?;
        from.seek(SeekFrom::Start(offset))?;
        io::copy(&mut from.take(len), &mut File::create(&setup)?)?;
        Ok(())
    })();
    if let Err(e) = extracted {
        let _ = proxy.send_event(Msg::Failed(format!("Could not unpack the setup: {e}")));
        return;
    }
    let child = Command::new(&setup)
        .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-"])
        .raw_arg(format!("/LOG=\"{}\"", log.display()))
        .raw_arg(format!("/DIR=\"{}\"", dir.display()))
        .arg(if desktop {
            "/MERGETASKS=desktopicon"
        } else {
            "/MERGETASKS=!desktopicon"
        })
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            let _ = fs::remove_file(&setup);
            let _ = proxy.send_event(Msg::Failed(format!("Could not start the setup: {e}")));
            return;
        }
    };
    let version = dir.join("versions").join(VERSION);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(_) => break None,
        }
        let done = size(&version) as f64 / installed.max(1) as f64;
        let _ = proxy.send_event(Msg::Progress(done.min(0.99)));
        thread::sleep(Duration::from_millis(150));
    };
    let _ = fs::remove_file(&setup);
    let _ = proxy.send_event(match status {
        Some(s) if s.success() => Msg::Done,
        // Inno's exit codes: 5 when a file could not be replaced, as when Renegade is running.
        _ => Msg::Failed(format!(
            "Renegade could not be installed. If it is running, close it and try again. Details: {}",
            log.display()
        )),
    });
}

fn simulate(proxy: &EventLoopProxy<Msg>) {
    for i in 0..=60 {
        let _ = proxy.send_event(Msg::Progress(f64::from(i) / 60.0));
        thread::sleep(Duration::from_millis(100));
    }
    let _ = proxy.send_event(Msg::Done);
}

fn size(dir: &Path) -> u64 {
    fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| match e.metadata() {
                    Ok(m) if m.is_dir() => size(&e.path()),
                    Ok(m) => m.len(),
                    Err(_) => 0,
                })
                .sum()
        })
        .unwrap_or(0)
}

/// Inno's own wizard, when this window cannot be shown: the setup run as it is.
fn classic(exe: &Path, found: Option<&payload::Payload>) {
    let Some(p) = found else { return };
    let setup = std::env::temp_dir().join(format!(
        "renegade-{VERSION}-setup-{}.exe",
        std::process::id()
    ));
    let extracted = File::open(exe).and_then(|mut from| {
        from.seek(SeekFrom::Start(p.offset))?;
        io::copy(&mut from.take(p.len), &mut File::create(&setup)?)
    });
    if extracted.is_ok() {
        let _ = Command::new(&setup).status();
    }
    let _ = fs::remove_file(&setup);
}

fn message(text: &str) {
    rfd::MessageDialog::new()
        .set_title("Renegade")
        .set_description(text)
        .show();
}

/// Where Renegade is installed already (Inno's uninstall entry), so an update goes there.
fn installed_dir() -> Option<PathBuf> {
    reg_value(UNINSTALL_KEY, "InstallLocation")
        .map(|v| PathBuf::from(v.trim_end_matches('\\')))
        .filter(|p| !p.as_os_str().is_empty())
}

fn default_dir() -> PathBuf {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_default();
    local.join("Programs").join("Renegade")
}

/// Whether Renegade is the default browser, read as the app reads it (hardware.rs).
fn is_default() -> bool {
    let key = r"HKCU\Software\Microsoft\Windows\Shell\Associations\UrlAssociations\http";
    ["UserChoiceLatest", "UserChoice"]
        .iter()
        .any(|k| reg_value(&format!(r"{key}\{k}"), "ProgId").as_deref() == Some("RenegadeURL"))
}

/// A string value through `reg query`: this crate keeps to safe code (AGENTS rule 3).
fn reg_value(key: &str, name: &str) -> Option<String> {
    let out = Command::new("reg")
        .args(["query", key, "/v", name])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    parse_reg(&String::from_utf8_lossy(&out.stdout), name)
}

fn parse_reg(out: &str, name: &str) -> Option<String> {
    out.lines().find_map(|line| {
        let rest = line.trim_start().strip_prefix(name)?;
        let (_, value) = rest.split_once("REG_SZ")?;
        Some(value.trim().to_string())
    })
}

/// A JavaScript string literal.
fn js(s: &str) -> String {
    let mut out = String::from('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '<' => out.push_str("\\u003c"),
            c if (c as u32) < 0x20 || c == '\u{2028}' || c == '\u{2029}' => {
                out.push_str(&format!("\\u{:04x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reg_output() {
        let out = "\r\nHKEY_CURRENT_USER\\Software\\X\r\n    InstallLocation    REG_SZ    C:\\Users\\a b\\Renegade\\\r\n\r\n";
        assert_eq!(
            parse_reg(out, "InstallLocation").as_deref(),
            Some("C:\\Users\\a b\\Renegade\\")
        );
        assert_eq!(parse_reg("ERROR: not found", "ProgId"), None);
    }

    #[test]
    fn js_strings() {
        assert_eq!(js(r#"C:\a "b"</script>"#), r#""C:\\a \"b\"\u003c/script>""#);
        assert_eq!(js("a\nb"), "\"a\\u000ab\"");
    }
}
