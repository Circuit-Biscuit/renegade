//! The launcher (docs/specs/updater.md, "Install layout"), `renegade.exe` at the root of an
//! install: starts `versions/<version>/renegade.exe` (CEF's bootstrap, D21) for the version
//! `current.json` names, with this program's arguments, and waits a minute. Still running then,
//! the version is healthy; failing before that, it is started again, and rolled back after its
//! third failure. In a portable copy (a `portable` file beside the launcher, as the zip has) the
//! profile is `profile\` beside it too, and the launcher grants the folder what the installer
//! grants, since a zip cannot carry it (D74). It changes so rarely that it is never updated in place: a release that needs
//! a newer one says so (`min_launcher`) and comes as the installer.
#![windows_subsystem = "windows"]
#![forbid(unsafe_code)]

use renegade_updater::install::{Install, LAUNCHER, Run, launch};
use std::{
    env, fs,
    process::{Command, ExitCode},
    thread,
    time::{Duration, Instant},
};

/// A version that runs this long is healthy.
// ponytail: alive a minute stands for "ran a minute and showed a window"; the app can mark
// itself once it reports a window shown, if a version that hangs before its window shows up.
const HEALTHY_AFTER: Duration = Duration::from_secs(60);

/// Chromium's capability SIDs `chromeInstallFiles` and `lpacChromeInstallFiles`: its
/// AppContainer services (WebXR's device service, the on-device model) start only if they may
/// read and execute the program (S6). The installer grants them on the install folder.
const SANDBOX_SIDS: [&str; 2] = [
    "S-1-15-3-1024-3424233489-972189580-2057154623-747635277-1604371224-316187997-3786583170-1043257646",
    "S-1-15-3-1024-2302894289-466761758-1166120688-1039016420-2430351297-4240214049-4028510897-3317428798",
];

/// Grants [`SANDBOX_SIDS`] read and execute on `dir`, inherited by its files, as the installer
/// does. At each start, since a copied or unpacked folder loses it; `icacls` takes about a tenth
/// of a second. A failure (a drive without permissions) only costs immersive WebXR.
fn grant_sandbox(dir: &std::path::Path) {
    let mut icacls = Command::new("icacls");
    icacls.arg(dir).arg("/grant:r");
    for sid in SANDBOX_SIDS {
        icacls.arg(format!("*{sid}:(OI)(CI)(RX)"));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // CREATE_NO_WINDOW: the launcher has no console, and icacls would open one.
        icacls.creation_flags(0x0800_0000);
    }
    let _ = icacls.output();
}

fn main() -> ExitCode {
    let Some(dir) = env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.to_path_buf()))
    else {
        return ExitCode::FAILURE;
    };
    let install = Install::new(dir.clone());
    let mut args: Vec<_> = env::args_os().skip(1).collect();
    if dir.join("portable").exists() {
        grant_sandbox(&dir);
        let mut profile = std::ffi::OsString::from("--profile=");
        profile.push(dir.join("profile"));
        args.insert(0, profile);
    }
    let result = launch(&install, |version| {
        let mut child = Command::new(version.join("renegade.exe"))
            .args(&args)
            // The app tells the updater which launcher it has (a release's `min_launcher`).
            .env("RENEGADE_LAUNCHER", LAUNCHER.to_string())
            .spawn()?;
        let start = Instant::now();
        while start.elapsed() < HEALTHY_AFTER {
            if let Some(status) = child.try_wait()? {
                return Ok(Run::Ended {
                    success: status.success(),
                });
            }
            thread::sleep(Duration::from_millis(250));
        }
        Ok(Run::Healthy)
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // No console and no window of its own: the reason goes beside it.
            let _ = fs::write(dir.join("launcher.log"), e.to_string());
            ExitCode::FAILURE
        }
    }
}
