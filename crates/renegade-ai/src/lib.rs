//! The AI core ([docs/specs/ai.md](../../../docs/specs/ai.md)).
//!
//! Features ask for a [`Role`], not a model, and send their work through the one [`Queue`],
//! which picks the model, runs one job at a time, answers repeats from its cache and keeps
//! paid work under the user's monthly cap. The provider speaks the OpenAI-compatible API
//! ([`OpenAiCompat`], D8). What a model answers is text: the feature that asked parses it into
//! its own fixed format and validates it (AGENTS.md rule 9); nothing here runs it.

mod cloud;
mod detect;
mod hardware;
mod ollama;
mod openai;
mod prompt;
mod queue;
mod recall;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use cloud::{Cloud, Kind, Provider};
pub use detect::{Catalog, CatalogModel, Detected, Probe, Running, detect};
pub use hardware::{Gpu, Hardware, TierPick};
pub use ollama::{Installer, OllamaAdmin, Pull, serve};
pub use openai::OpenAiCompat;
pub use prompt::untrusted;
pub use queue::{Budget, Job, JobHandle, Output, Price, Priority, Queue, Sent, Work, month_of};
pub use recall::Index;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the AI provider could not be reached: {0}")]
    Http(String),
    #[error("the AI provider answered with status {0}")]
    Status(u16),
    #[error("the AI provider's answer could not be read: {0}")]
    BadReply(String),
    #[error("the AI provider's address is not usable: {0}")]
    BadAddress(String),
    #[error("no model is set for the {0:?} role")]
    NoModel(Role),
    #[error("this month's AI spending cap is reached")]
    OverCap,
    #[error("sending {0:?} to the cloud provider needs the user's yes first")]
    NeedsConsent(Kind),
    #[error("setting up Ollama failed: {0}")]
    Install(String),
    #[error("the models pack could not be read: {0}")]
    BadPack(String),
    #[error("the AI queue has stopped")]
    Closed,
}

pub type Result<T> = std::result::Result<T, Error>;

/// What a feature needs a model for (the spec's Roles table).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Follows a schema reliably: Forge, Reforge, session summaries.
    Think,
    /// Small and quick: classification, short names, the judge's quick checks.
    Fast,
    /// An embedding model: tab clustering, semantic history search.
    Embed,
    /// Vision. Optional; features degrade to the DOM alone.
    See,
}

/// Which model plays each role. Several roles may name one model.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Roles(pub BTreeMap<Role, String>);

impl Roles {
    pub fn model(&self, role: Role) -> Option<&str> {
        self.0.get(&role).map(String::as_str)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Speaker {
    System,
    User,
    Assistant,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Message {
    pub role: Speaker,
    pub content: String,
}

impl Message {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: Speaker::System,
            content: content.into(),
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: Speaker::User,
            content: content.into(),
        }
    }
}

/// A JSON schema the provider is asked to hold the answer to, where it can. The answer is
/// validated by the feature regardless.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Schema {
    pub name: String,
    pub schema: serde_json::Value,
}

// ponytail: no images (the `see` role) and no streaming yet; add them with the first feature
// that needs them (screenshot-assisted ad detection; a panel that shows the answer as it comes).
#[derive(Clone, Debug, PartialEq)]
pub struct ChatRequest {
    pub model: String,
    pub messages: Vec<Message>,
    pub schema: Option<Schema>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChatReply {
    pub text: String,
    pub usage: Usage,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Embeddings {
    /// One vector per input, in the inputs' order.
    pub vectors: Vec<Vec<f32>>,
    pub usage: Usage,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelInfo {
    pub id: String,
}

/// A model server. Blocking: the queue calls it on its own thread (D75).
pub trait AiProvider: Send + Sync {
    fn models(&self) -> Result<Vec<ModelInfo>>;
    fn chat(&self, request: &ChatRequest) -> Result<ChatReply>;
    fn embed(&self, model: &str, inputs: &[String]) -> Result<Embeddings>;
}
