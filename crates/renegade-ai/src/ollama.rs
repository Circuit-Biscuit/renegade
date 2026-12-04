//! The managed Ollama (the spec's road 2, D78): the upstream installer, checked against the
//! `models` pack's SHA-256 before it runs, installed per user and silently; models pulled and
//! deleted through Ollama's own API on this computer; uninstalled with its own uninstaller.
//! The installer's download is the app's, through the engine's network (D22); the models'
//! downloads are Ollama's, from its registry.

use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use serde::Deserialize;
use serde_json::json;
use ureq::Agent;
use url::Url;

use crate::{Error, Result, openai::is_loopback};

/// The installer and the server open no console window (Windows' CREATE_NO_WINDOW).
fn no_window(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(command, 0x0800_0000);
    command
}

/// The installer the `models` pack pins, and how to run it.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Installer {
    pub version: String,
    pub url: String,
    /// Lowercase hex.
    pub sha256: String,
    pub size_mb: u64,
    /// Its arguments; `{dir}` is the folder to install to.
    pub install_args: Vec<String>,
    /// The program it installs, in that folder.
    pub exe: String,
    /// The uninstaller it leaves there, and its arguments.
    pub uninstaller: String,
    pub uninstall_args: Vec<String>,
}

fn io(what: &str, e: std::io::Error) -> Error {
    Error::Install(format!("{what}: {e}"))
}

impl Installer {
    /// The downloaded file is the pinned one, byte for byte. Nothing runs before this passes.
    pub fn verify(&self, file: &Path) -> Result<()> {
        let mut file = File::open(file).map_err(|e| io("cannot open the installer", e))?;
        let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
        let mut buffer = vec![0; 1 << 20];
        loop {
            match file
                .read(&mut buffer)
                .map_err(|e| io("cannot read the installer", e))?
            {
                0 => break,
                n => hash.update(&buffer[..n]),
            }
        }
        let hex: String = hash
            .finish()
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        match hex == self.sha256.to_ascii_lowercase() {
            true => Ok(()),
            false => Err(Error::Install(
                "the installer is not the one the pack names".into(),
            )),
        }
    }

    /// Verifies `installer`, runs it into `dir` and waits for it. Blocking: never on a CEF
    /// thread. Ollama's installer is an Inno Setup one that installs per user.
    pub fn install(&self, installer: &Path, dir: &Path) -> Result<PathBuf> {
        self.verify(installer)?;
        let dir_text = dir.to_string_lossy();
        let args = self
            .install_args
            .iter()
            .map(|a| a.replace("{dir}", &dir_text));
        run(Command::new(installer).args(args), "the installer")?;
        let exe = dir.join(&self.exe);
        match exe.is_file() {
            true => Ok(exe),
            false => Err(Error::Install(format!(
                "the installer left no {}",
                self.exe
            ))),
        }
    }

    /// Runs the uninstaller Ollama left in `dir` and waits for it. Only for a `dir` Renegade
    /// installed to.
    pub fn uninstall(&self, dir: &Path) -> Result<()> {
        run(
            Command::new(dir.join(&self.uninstaller)).args(&self.uninstall_args),
            "the uninstaller",
        )
    }
}

fn run(command: &mut Command, what: &str) -> Result<()> {
    let status = no_window(command)
        .stdin(Stdio::null())
        .status()
        .map_err(|e| io(&format!("cannot start {what}"), e))?;
    match status.success() {
        true => Ok(()),
        false => Err(Error::Install(format!("{what} failed ({status})"))),
    }
}

/// Starts Ollama's server, when it is installed but not answering. It keeps running after
/// Renegade closes, as Ollama's own tray app would.
pub fn serve(exe: &Path) -> Result<Child> {
    no_window(Command::new(exe).arg("serve"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| io("cannot start Ollama", e))
}

/// Where a model pull is: one line of Ollama's progress.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Pull {
    #[serde(default)]
    pub status: String,
    /// The layer being downloaded, when there is one.
    #[serde(default)]
    pub digest: Option<String>,
    #[serde(default)]
    pub total: u64,
    #[serde(default)]
    pub completed: u64,
}

/// Ollama's own management API on this computer: pulling and deleting models. Not a provider
/// (chat and embeddings go through [`crate::OpenAiCompat`] at `<base>/v1`).
pub struct OllamaAdmin {
    base: String,
    agent: Agent,
}

impl OllamaAdmin {
    /// `base` is Ollama's address, `http://127.0.0.1:11434`: on this computer only (D75).
    pub fn new(base: &str) -> Result<Self> {
        let url = Url::parse(base).map_err(|e| Error::BadAddress(e.to_string()))?;
        if url.scheme() != "http" || !is_loopback(&url) {
            return Err(Error::BadAddress("not a server on this computer".into()));
        }
        // A pull of a large model takes as long as it takes; Ollama answers each step at once.
        let agent = Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .max_redirects(0)
            .build()
            .new_agent();
        Ok(Self {
            base: base.trim_end_matches('/').to_owned(),
            agent,
        })
    }

    /// Pulls `model`, telling `progress` each step, until Ollama says it is done. Blocking.
    pub fn pull(&self, model: &str, mut progress: impl FnMut(&Pull)) -> Result<()> {
        let mut answer = self
            .agent
            .post(format!("{}/api/pull", self.base))
            .send_json(json!({ "model": model, "stream": true }))
            .map_err(http)?;
        let reader = BufReader::new(answer.body_mut().as_reader());
        for line in reader.lines() {
            let line = line.map_err(|e| Error::Http(e.to_string()))?;
            if line.trim().is_empty() {
                continue;
            }
            #[derive(Deserialize)]
            struct Line {
                error: Option<String>,
                #[serde(flatten)]
                pull: Pull,
            }
            let line: Line =
                serde_json::from_str(&line).map_err(|e| Error::BadReply(e.to_string()))?;
            if let Some(error) = line.error {
                return Err(Error::Install(format!(
                    "Ollama could not pull {model}: {error}"
                )));
            }
            progress(&line.pull);
            if line.pull.status == "success" {
                return Ok(());
            }
        }
        Err(Error::BadReply(format!(
            "the pull of {model} ended without success"
        )))
    }

    /// Deletes `model` from Ollama. One that is not there is not an error.
    pub fn delete(&self, model: &str) -> Result<()> {
        match self
            .agent
            .delete(format!("{}/api/delete", self.base))
            .force_send_body()
            .send_json(json!({ "model": model }))
        {
            Ok(_) | Err(ureq::Error::StatusCode(404)) => Ok(()),
            Err(e) => Err(http(e)),
        }
    }
}

fn http(e: ureq::Error) -> Error {
    match e {
        ureq::Error::StatusCode(status) => Error::Status(status),
        e => Error::Http(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::mpsc;

    fn sha256(bytes: &[u8]) -> String {
        let digest = ring::digest::digest(&ring::digest::SHA256, bytes);
        digest.as_ref().iter().map(|b| format!("{b:02x}")).collect()
    }

    /// A folder of its own under the system's temporary folder, removed by the test.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("renegade-ai-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn installer(sha256: String) -> Installer {
        Installer {
            version: "test".into(),
            url: "https://example.invalid/setup.exe".into(),
            sha256,
            size_mb: 1,
            install_args: vec!["{dir}".into()],
            exe: "ollama.exe".into(),
            uninstaller: "unins000.cmd".into(),
            uninstall_args: Vec::new(),
        }
    }

    #[test]
    fn the_seed_pack_pins_an_installer() {
        let catalog =
            crate::Catalog::from_pack(include_str!("../../../packs/models/models.json")).unwrap();
        let ollama = catalog.ollama.unwrap();
        assert_eq!(ollama.sha256.len(), 64);
        assert!(ollama.url.starts_with("https://"));
        assert!(ollama.install_args.iter().any(|a| a.contains("{dir}")));
    }

    #[cfg(windows)]
    #[test]
    fn a_fake_installer_runs_only_when_its_hash_matches_and_uninstalls() {
        let work = scratch("install");
        // Installs a stand-in program and an uninstaller that removes it.
        let fake = concat!(
            "@echo off\r\n",
            "mkdir \"%~1\" 2>nul\r\n",
            "echo.>\"%~1/ollama.exe\"\r\n",
            "(echo @del \"%%~dp0ollama.exe\")>\"%~1/unins000.cmd\"\r\n",
        )
        .as_bytes();
        let setup = work.join("setup.cmd");
        std::fs::write(&setup, fake).unwrap();
        let dir = work.join("Ollama");

        let wrong = installer("00".repeat(32));
        assert!(matches!(
            wrong.install(&setup, &dir),
            Err(Error::Install(_))
        ));
        assert!(!dir.exists(), "an installer that does not match ran");

        let pinned = installer(sha256(fake));
        assert_eq!(
            pinned.install(&setup, &dir).unwrap(),
            dir.join("ollama.exe")
        );
        pinned.uninstall(&dir).unwrap();
        assert!(!dir.join("ollama.exe").exists());
        std::fs::remove_dir_all(&work).unwrap();
    }

    #[test]
    fn verify_reads_large_files_in_pieces() {
        let work = scratch("verify");
        let file = work.join("big");
        let bytes: Vec<u8> = (0..3_000_000u32).map(|i| i as u8).collect();
        std::fs::write(&file, &bytes).unwrap();
        installer(sha256(&bytes).to_ascii_uppercase())
            .verify(&file)
            .unwrap();
        std::fs::write(&file, &bytes[1..]).unwrap();
        assert!(installer(sha256(&bytes)).verify(&file).is_err());
        std::fs::remove_dir_all(&work).unwrap();
    }

    /// Answers one request with `status` and `body`; sends back the request's head and its JSON.
    fn stub(
        status: u16,
        body: &'static str,
    ) -> (String, mpsc::Receiver<(String, serde_json::Value)>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap();
                }
                head.push_str(&line);
                if line == "\r\n" {
                    break;
                }
            }
            let mut sent = vec![0; length];
            reader.read_exact(&mut sent).unwrap();
            write!(
                stream,
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            let _ = tx.send((head, serde_json::from_slice(&sent).unwrap_or_default()));
        });
        (base, rx)
    }

    #[test]
    fn a_pull_reports_each_step_until_success() {
        let (base, sent) = stub(
            200,
            "{\"status\":\"pulling manifest\"}\n\
             {\"status\":\"pulling abc\",\"digest\":\"sha256:abc\",\"total\":100,\"completed\":40}\n\
             {\"status\":\"pulling abc\",\"digest\":\"sha256:abc\",\"total\":100,\"completed\":100}\n\
             {\"status\":\"verifying sha256 digest\"}\n{\"status\":\"success\"}\n",
        );
        let mut steps = Vec::new();
        OllamaAdmin::new(&base)
            .unwrap()
            .pull("small:1b", |p| steps.push(p.clone()))
            .unwrap();
        assert_eq!(steps.len(), 5);
        assert_eq!((steps[1].completed, steps[1].total), (40, 100));
        assert_eq!(steps[1].digest.as_deref(), Some("sha256:abc"));
        let (head, body) = sent.recv().unwrap();
        assert!(head.starts_with("POST /api/pull "));
        assert_eq!(body, json!({ "model": "small:1b", "stream": true }));
    }

    #[test]
    fn a_pull_that_fails_or_stops_short_is_an_error() {
        let (base, _) = stub(
            200,
            "{\"status\":\"pulling manifest\"}\n{\"error\":\"file does not exist\"}\n",
        );
        let error = OllamaAdmin::new(&base)
            .unwrap()
            .pull("nope", |_| {})
            .unwrap_err();
        assert!(error.to_string().contains("file does not exist"), "{error}");
        let (base, _) = stub(200, "{\"status\":\"pulling manifest\"}\n");
        assert!(
            OllamaAdmin::new(&base)
                .unwrap()
                .pull("cut", |_| {})
                .is_err()
        );
    }

    #[test]
    fn delete_sends_the_model_and_a_missing_one_is_fine() {
        let (base, sent) = stub(200, "");
        OllamaAdmin::new(&base).unwrap().delete("small:1b").unwrap();
        let (head, body) = sent.recv().unwrap();
        assert!(head.starts_with("DELETE /api/delete "));
        assert_eq!(body, json!({ "model": "small:1b" }));
        let (base, _) = stub(404, r#"{"error":"model not found"}"#);
        OllamaAdmin::new(&base).unwrap().delete("gone").unwrap();
    }

    #[test]
    fn the_admin_api_is_reached_only_on_this_computer() {
        assert!(OllamaAdmin::new("http://ollama.example:11434").is_err());
        assert!(OllamaAdmin::new("https://127.0.0.1:11434").is_err());
    }
}
