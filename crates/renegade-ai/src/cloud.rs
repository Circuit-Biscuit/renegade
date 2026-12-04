//! The API-key road (the spec's road 3, D79): cloud providers from the `models` pack, reached
//! through the engine's network, and the kinds of content each needs the user's yes for.

use std::collections::BTreeSet;

use renegade_engine::Requester;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{Error, OpenAiCompat, Price, Result};

/// A kind of content a feature sends to a model. With a cloud provider, each needs its own
/// yes before the first job that sends it (the spec's principle 6); with a local model, none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// Parts of a page's structure and text: Forge and Reforge.
    PageSnapshots,
    /// Pictures of a page: the `see` role.
    Screenshots,
    /// Open tabs' titles and addresses: triage, naming groups, session summaries.
    TabTitles,
    /// History's titles and addresses: semantic history search.
    History,
}

/// What a cloud setup adds to the queue: what it charges, and the kinds the user said yes to.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cloud {
    pub price: Price,
    pub consents: BTreeSet<Kind>,
}

/// A provider the `models` pack offers by name.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    pub id: String,
    pub name: String,
    /// Its OpenAI-compatible API, up to the version segment. None: the user gives it (Azure's
    /// is the user's own resource; "any compatible address").
    pub base: Option<String>,
    /// The header that carries the key, and what goes before the key in it.
    #[serde(default = "authorization")]
    pub auth_header: String,
    #[serde(default = "bearer")]
    pub auth_prefix: String,
}

fn authorization() -> String {
    "Authorization".into()
}

fn bearer() -> String {
    "Bearer ".into()
}

impl Provider {
    /// The provider at its base, or at `base` where the user gives it, with `key`.
    pub fn connect(
        &self,
        base: Option<&str>,
        key: &str,
        requester: Requester,
    ) -> Result<OpenAiCompat> {
        let base = base
            .or(self.base.as_deref())
            .ok_or_else(|| Error::BadAddress(format!("{} needs its address", self.name)))?;
        let value = Zeroizing::new(format!("{}{key}", self.auth_prefix));
        OpenAiCompat::remote(base, (self.auth_header.clone(), value), requester)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AiProvider, Catalog};
    use renegade_engine::{AppAnswer, AppRequest};
    use std::sync::{Arc, Mutex};

    fn seed() -> Catalog {
        Catalog::from_pack(include_str!("../../../packs/models/models.json")).unwrap()
    }

    #[test]
    fn the_seed_pack_offers_the_specs_providers_over_https() {
        let catalog = seed();
        for name in [
            "OpenAI",
            "Anthropic",
            "Google Gemini",
            "Mistral",
            "Groq",
            "OpenRouter",
            "xAI",
            "DeepSeek",
            "Together",
            "Fireworks",
            "Azure OpenAI",
        ] {
            assert!(catalog.providers.iter().any(|p| p.name == name), "{name}");
        }
        for provider in &catalog.providers {
            if let Some(base) = &provider.base {
                assert!(base.starts_with("https://"), "{}", provider.id);
            }
        }
        assert!(catalog.default_price.input > 0 && catalog.default_price.output > 0);
    }

    #[test]
    fn a_cloud_provider_goes_through_the_requester_with_its_key_header() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&sent);
        let requester: Requester = Arc::new(move |request: AppRequest| {
            log.lock().unwrap().push(request);
            Ok(AppAnswer {
                status: 200,
                body: br#"{"data":[{"id":"cloud-model"}]}"#.to_vec(),
            })
        });
        let catalog = seed();
        let azure = catalog.providers.iter().find(|p| p.id == "azure").unwrap();
        assert!(azure.connect(None, "k", Arc::clone(&requester)).is_err());
        let provider = azure
            .connect(
                Some("https://mine.openai.azure.example/openai/v1/"),
                "secret",
                requester,
            )
            .unwrap();
        assert_eq!(provider.models().unwrap()[0].id, "cloud-model");
        let sent = sent.lock().unwrap();
        assert_eq!(sent[0].method, "GET");
        assert_eq!(
            sent[0].url,
            "https://mine.openai.azure.example/openai/v1/models"
        );
        assert_eq!(
            sent[0].headers,
            [("api-key".to_owned(), "secret".to_owned())]
        );
    }

    /// The engine stops at a redirect and says so (D79); a 3xx that reaches the provider anyway
    /// is an error too. Either way nothing is asked of the address it names.
    #[test]
    fn a_redirect_is_never_followed_with_the_key() {
        let openai = seed()
            .providers
            .into_iter()
            .find(|p| p.id == "openai")
            .unwrap();
        for answer in [
            Err("redirected (302), not followed".to_owned()),
            Ok(AppAnswer {
                status: 307,
                body: Vec::new(),
            }),
        ] {
            let sent = Arc::new(Mutex::new(Vec::new()));
            let log = Arc::clone(&sent);
            let requester: Requester = Arc::new(move |request: AppRequest| {
                log.lock().unwrap().push(request.url);
                answer.clone()
            });
            let provider = openai.connect(None, "secret", requester).unwrap();
            assert!(provider.models().is_err());
            assert_eq!(*sent.lock().unwrap(), ["https://api.openai.com/v1/models"]);
        }
    }

    #[test]
    fn a_cloud_providers_errors_and_addresses() {
        let requester: Requester = Arc::new(|_| {
            Ok(AppAnswer {
                status: 401,
                body: b"{}".to_vec(),
            })
        });
        let openai = seed()
            .providers
            .into_iter()
            .find(|p| p.id == "openai")
            .unwrap();
        let provider = openai
            .connect(None, "wrong", Arc::clone(&requester))
            .unwrap();
        assert!(matches!(provider.models(), Err(Error::Status(401))));
        let auth = (
            "Authorization".to_owned(),
            Zeroizing::new("Bearer k".to_owned()),
        );
        for base in ["http://api.example/v1", "not an address"] {
            assert!(OpenAiCompat::remote(base, auth.clone(), Arc::clone(&requester)).is_err());
        }
        let down: Requester = Arc::new(|_| Err("offline".into()));
        let provider = openai.connect(None, "k", down).unwrap();
        assert!(matches!(provider.models(), Err(Error::Http(_))));
    }
}
