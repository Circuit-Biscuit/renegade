//! Finding AI software already on this computer (the spec's road 1): the `models` pack's
//! probes, each a runtime's usual ports on loopback and its commands on `PATH`. Read-only:
//! one model-list call per port, and a look at `PATH`'s folders.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::Path;
use std::thread;
use std::time::Duration;

use serde::Deserialize;

use crate::{AiProvider, Error, OpenAiCompat, Result, Role};

/// A server on this computer answers at once; one that does not is not there.
const PROBE_TIMEOUT: Duration = Duration::from_millis(500);
/// A model list is small; a server that takes longer is not one to use.
const PROBE_CALL_TIMEOUT: Duration = Duration::from_secs(3);

/// The `models` pack (`packs/models/models.json`): what detection and the setup need of it.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Catalog {
    pub probes: Vec<Probe>,
    pub models: Vec<CatalogModel>,
    #[serde(default)]
    pub tiers: Vec<crate::TierPick>,
    /// The cloud providers offered by name (road 3).
    #[serde(default)]
    pub providers: Vec<crate::Provider>,
    /// What a cloud model is counted at against the cap when the provider's price is not
    /// known: on the high side.
    #[serde(default)]
    pub default_price: crate::Price,
    /// The managed setup's installer; none: no managed setup offered.
    #[serde(default)]
    pub ollama: Option<crate::Installer>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Probe {
    pub runtime: String,
    pub ports: Vec<u16>,
    /// The API's path on the server, up to its version segment: `/v1`.
    pub path: String,
    #[serde(default)]
    pub commands: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogModel {
    pub name: String,
    pub roles: Vec<Role>,
    pub download_mb: u64,
}

impl Catalog {
    pub fn from_pack(json: &str) -> Result<Self> {
        serde_json::from_str(json).map_err(|e| Error::BadPack(e.to_string()))
    }

    /// The roles an installed model suits: those of the catalog's entry of that name, else of
    /// every entry of its family (the name before the `:` tag). None for a model it does not
    /// know.
    pub fn roles_of(&self, id: &str) -> BTreeSet<Role> {
        let family = |name: &str| name.split(':').next().unwrap_or(name).to_owned();
        let exact: BTreeSet<Role> = self
            .models
            .iter()
            .filter(|m| m.name == id)
            .flat_map(|m| m.roles.iter().copied())
            .collect();
        if !exact.is_empty() {
            return exact;
        }
        self.models
            .iter()
            .filter(|m| family(&m.name) == family(id))
            .flat_map(|m| m.roles.iter().copied())
            .collect()
    }
}

/// A runtime whose server answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Running {
    pub runtime: String,
    /// The provider's base address: `http://127.0.0.1:11434/v1`.
    pub base: String,
    /// Its models' ids, as it lists them.
    pub models: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Detected {
    pub running: Vec<Running>,
    /// Runtimes whose command is on `PATH` but whose server did not answer: installed, not
    /// started.
    pub installed: Vec<String>,
}

/// Probes every runtime of the catalog, at once. `path` is the `PATH` variable to look in.
pub fn detect(catalog: &Catalog, path: Option<&OsStr>) -> Detected {
    // A port two runtimes share is asked once, for the first.
    let mut asked = BTreeSet::new();
    let targets: Vec<(&Probe, String)> = catalog
        .probes
        .iter()
        .flat_map(|probe| probe.ports.iter().map(move |port| (probe, *port)))
        .filter(|(_, port)| asked.insert(*port))
        .map(|(probe, port)| (probe, format!("http://127.0.0.1:{port}{}", probe.path)))
        .collect();
    let running: Vec<Running> = thread::scope(|scope| {
        let asks: Vec<_> = targets
            .iter()
            .map(|(probe, base)| scope.spawn(move || ask(probe, base)))
            .collect();
        asks.into_iter()
            .filter_map(|a| a.join().ok().flatten())
            .collect()
    });
    let dirs: Vec<_> = path
        .map(|p| std::env::split_paths(p).collect())
        .unwrap_or_default();
    let installed = catalog
        .probes
        .iter()
        .filter(|probe| !running.iter().any(|r| r.runtime == probe.runtime))
        .filter(|probe| {
            probe
                .commands
                .iter()
                .any(|c| dirs.iter().any(|d| has_command(d, c)))
        })
        .map(|probe| probe.runtime.clone())
        .collect();
    Detected { running, installed }
}

fn ask(probe: &Probe, base: &str) -> Option<Running> {
    let provider =
        OpenAiCompat::with_timeouts(base, None, PROBE_TIMEOUT, PROBE_CALL_TIMEOUT).ok()?;
    let models = provider.models().ok()?;
    Some(Running {
        runtime: probe.runtime.clone(),
        base: base.to_owned(),
        models: models.into_iter().map(|m| m.id).collect(),
    })
}

fn has_command(dir: &Path, command: &str) -> bool {
    let file = dir.join(command);
    file.with_extension("exe").is_file() || file.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn seed() -> Catalog {
        Catalog::from_pack(include_str!("../../../packs/models/models.json")).unwrap()
    }

    #[test]
    fn the_seed_pack_reads_and_its_tiers_name_known_models() {
        let catalog = seed();
        assert!(catalog.probes.iter().any(|p| p.runtime == "Ollama"));
        let pack: serde_json::Value =
            serde_json::from_str(include_str!("../../../packs/models/models.json")).unwrap();
        for tier in pack["tiers"].as_array().unwrap() {
            for role in ["think", "fast", "embed", "see"] {
                if let Some(name) = tier[role].as_str() {
                    let model = catalog.models.iter().find(|m| m.name == name);
                    let role: Role = serde_json::from_value(role.into()).unwrap();
                    assert!(
                        model.is_some_and(|m| m.roles.contains(&role)),
                        "{name} as {role:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn installed_models_fit_roles_by_name_or_family() {
        let catalog = seed();
        let roles = |id| catalog.roles_of(id).into_iter().collect::<Vec<_>>();
        assert_eq!(roles("nomic-embed-text:latest"), [Role::Embed]);
        assert_eq!(roles("qwen3:14b"), [Role::Think]);
        assert_eq!(roles("qwen3:32b"), [Role::Think, Role::Fast]);
        assert_eq!(roles("someone/unknown-model"), []);
    }

    /// Answers model-list calls on a free port with `body`, as long as the test runs.
    fn server(body: &'static str) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut request = [0; 4096];
                let _ = stream.read(&mut request);
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        port
    }

    /// A port nothing listens on.
    fn closed_port() -> u16 {
        TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    #[test]
    fn a_fake_server_on_a_runtimes_port_is_found_with_its_models() {
        let ollama = server(r#"{"data":[{"id":"qwen3:8b"},{"id":"nomic-embed-text:latest"}]}"#);
        let quiet = closed_port();
        let bin = std::env::temp_dir().join(format!("renegade-ai-detect-{quiet}"));
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("lms.exe"), b"").unwrap();
        std::fs::write(bin.join("ollama.exe"), b"").unwrap();
        let catalog = Catalog::from_pack(&format!(
            r#"{{"probes":[
                {{"runtime":"Ollama","ports":[{ollama}],"path":"/v1","commands":["ollama"]}},
                {{"runtime":"Shares its port","ports":[{ollama}],"path":"/v1"}},
                {{"runtime":"LM Studio","ports":[{quiet}],"path":"/v1","commands":["lms"]}},
                {{"runtime":"Absent","ports":[{quiet}],"path":"/v1","commands":["absent"]}}
            ],"models":[]}}"#
        ))
        .unwrap();
        let path = std::env::join_paths([bin.clone()]).unwrap();
        let detected = detect(&catalog, Some(&path));
        std::fs::remove_dir_all(&bin).unwrap();
        assert_eq!(
            detected,
            Detected {
                running: vec![Running {
                    runtime: "Ollama".into(),
                    base: format!("http://127.0.0.1:{ollama}/v1"),
                    models: vec!["qwen3:8b".into(), "nomic-embed-text:latest".into()],
                }],
                installed: vec!["LM Studio".into()],
            }
        );
    }

    #[test]
    fn nothing_found_on_a_bare_computer() {
        let quiet = closed_port();
        let catalog = Catalog::from_pack(&format!(
            r#"{{"probes":[{{"runtime":"Ollama","ports":[{quiet}],"path":"/v1","commands":["ollama"]}}],"models":[]}}"#
        ))
        .unwrap();
        assert_eq!(detect(&catalog, None), Detected::default());
    }
}
