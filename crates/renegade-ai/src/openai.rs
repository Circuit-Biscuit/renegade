//! The OpenAI-compatible HTTP API (D8): Ollama, LM Studio, llama.cpp, vLLM and most cloud
//! providers speak it. Three calls: the model list, a chat completion, embeddings. To this
//! computer through `ureq`, to a cloud provider through the engine's network (D79).

use std::fmt;
use std::time::Duration;

use renegade_engine::{AppRequest, Requester};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use ureq::Agent;
use url::Url;
use zeroize::Zeroizing;

use crate::{AiProvider, ChatReply, ChatRequest, Embeddings, Error, ModelInfo, Result, Usage};

/// A local model can take minutes on slow hardware; a server that does not answer at all is
/// found out sooner.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const CALL_TIMEOUT: Duration = Duration::from_secs(600);
/// Embeddings of a large batch run to tens of megabytes of JSON; anything past this is not an
/// answer.
const MAX_REPLY: u64 = 64 << 20;

pub struct OpenAiCompat {
    /// Ends in the API's version segment, without a slash: `http://127.0.0.1:11434/v1`.
    base: String,
    /// The header that carries the key, and its value (`Authorization`, `Bearer <key>`).
    auth: Option<(String, Zeroizing<String>)>,
    wire: Wire,
}

/// How requests leave: `ureq` to a server on this computer (D75), the engine's network to any
/// other (D22, D79).
enum Wire {
    Local(Agent),
    Engine(Requester),
}

/// Never shows the key.
impl fmt::Debug for OpenAiCompat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAiCompat")
            .field("base", &self.base)
            .field("key", &self.auth.as_ref().map(|_| "…"))
            .finish()
    }
}

fn bearer(key: Option<String>) -> Option<(String, Zeroizing<String>)> {
    key.map(|key| {
        (
            "Authorization".to_owned(),
            Zeroizing::new(format!("Bearer {key}")),
        )
    })
}

impl OpenAiCompat {
    /// A server on this computer; `base` is the API's address up to its version segment.
    pub fn new(base: &str, key: Option<String>) -> Result<Self> {
        Self::with_timeouts(base, key, CONNECT_TIMEOUT, CALL_TIMEOUT)
    }

    pub(crate) fn with_timeouts(
        base: &str,
        key: Option<String>,
        connect: Duration,
        call: Duration,
    ) -> Result<Self> {
        let url = Url::parse(base).map_err(|e| Error::BadAddress(e.to_string()))?;
        // Plain HTTP: nothing leaves this computer, and no TLS stack joins the build.
        if url.scheme() != "http" {
            return Err(Error::BadAddress("not an http address".into()));
        }
        if !is_loopback(&url) {
            return Err(Error::BadAddress("not a server on this computer".into()));
        }
        let agent = Agent::config_builder()
            .timeout_connect(Some(connect))
            .timeout_global(Some(call))
            // A redirect could lead off this computer; these APIs do not redirect.
            .max_redirects(0)
            // Statuses are read in `call`.
            .http_status_as_error(false)
            .build()
            .new_agent();
        Ok(Self {
            base: base.trim_end_matches('/').to_owned(),
            auth: bearer(key),
            wire: Wire::Local(agent),
        })
    }

    /// A cloud provider over HTTPS, through the engine's network (`requester`): the user's
    /// proxy, Secure DNS and Chromium's certificate checks, no cookies. `auth` is the header
    /// that carries the key and its value (`Authorization`, `Bearer <key>`).
    pub fn remote(
        base: &str,
        auth: (String, Zeroizing<String>),
        requester: Requester,
    ) -> Result<Self> {
        let url = Url::parse(base).map_err(|e| Error::BadAddress(e.to_string()))?;
        if url.scheme() != "https" || url.host().is_none() {
            return Err(Error::BadAddress(
                "a cloud provider is reached over https only".into(),
            ));
        }
        Ok(Self {
            base: base.trim_end_matches('/').to_owned(),
            auth: Some(auth),
            wire: Wire::Engine(requester),
        })
    }

    fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        self.call("GET", path, None)
    }

    fn post<T: DeserializeOwned>(&self, path: &str, body: &Value) -> Result<T> {
        self.call("POST", path, Some(body))
    }

    fn call<T: DeserializeOwned>(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<T> {
        let url = format!("{}{path}", self.base);
        let mut headers: Vec<(String, String)> = Vec::new();
        if let Some((name, value)) = &self.auth {
            headers.push((name.clone(), value.as_str().to_owned()));
        }
        let body = body.map(|b| b.to_string().into_bytes());
        if body.is_some() {
            headers.push(("Content-Type".into(), "application/json".into()));
        }
        let (status, bytes) = match &self.wire {
            Wire::Local(agent) => local(agent, method, &url, &headers, body)?,
            Wire::Engine(requester) => {
                let answer = requester(AppRequest {
                    method: method.into(),
                    url,
                    headers,
                    body,
                })
                .map_err(Error::Http)?;
                (answer.status, answer.body)
            }
        };
        if !(200..300).contains(&status) {
            return Err(Error::Status(status));
        }
        serde_json::from_slice(&bytes).map_err(|e| Error::BadReply(e.to_string()))
    }
}

fn local(
    agent: &Agent,
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<Vec<u8>>,
) -> Result<(u16, Vec<u8>)> {
    let mut request = ureq::http::Request::builder().method(method).uri(url);
    for (name, value) in headers {
        request = request.header(name, value);
    }
    let request = request
        .body(body.unwrap_or_default())
        .map_err(|e| Error::Http(e.to_string()))?;
    let mut answer = agent.run(request).map_err(|e| Error::Http(e.to_string()))?;
    let bytes = answer
        .body_mut()
        .with_config()
        .limit(MAX_REPLY)
        .read_to_vec()
        .map_err(|e| Error::BadReply(e.to_string()))?;
    Ok((answer.status().as_u16(), bytes))
}

pub(crate) fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

#[derive(Deserialize)]
struct ModelList {
    data: Vec<ModelEntry>,
}

#[derive(Deserialize)]
struct ModelEntry {
    id: String,
}

#[derive(Deserialize)]
struct Completion {
    choices: Vec<Choice>,
    usage: Option<WireUsage>,
}

#[derive(Deserialize)]
struct Choice {
    message: ChoiceMessage,
}

#[derive(Deserialize)]
struct ChoiceMessage {
    content: Option<String>,
}

#[derive(Deserialize)]
struct WireUsage {
    #[serde(default)]
    prompt_tokens: u64,
    #[serde(default)]
    completion_tokens: u64,
}

/// The provider's count, or, for one that gives none, about four bytes a token: a paid provider
/// that leaves its usage out must still count against the cap.
fn usage(wire: Option<WireUsage>, sent: &Value, answer_bytes: usize) -> Usage {
    wire.map_or_else(
        || Usage {
            input_tokens: (sent.to_string().len() / 4) as u64,
            output_tokens: (answer_bytes / 4) as u64,
        },
        |u| Usage {
            input_tokens: u.prompt_tokens,
            output_tokens: u.completion_tokens,
        },
    )
}

#[derive(Deserialize)]
struct EmbeddingList {
    data: Vec<EmbeddingEntry>,
    usage: Option<WireUsage>,
}

#[derive(Deserialize)]
struct EmbeddingEntry {
    embedding: Vec<f32>,
    index: usize,
}

impl AiProvider for OpenAiCompat {
    fn models(&self) -> Result<Vec<ModelInfo>> {
        let list: ModelList = self.get("/models")?;
        Ok(list
            .data
            .into_iter()
            .map(|m| ModelInfo { id: m.id })
            .collect())
    }

    fn chat(&self, request: &ChatRequest) -> Result<ChatReply> {
        let mut body = json!({
            "model": request.model,
            "messages": request.messages,
            "stream": false,
        });
        if let Some(schema) = &request.schema {
            body["response_format"] = json!({
                "type": "json_schema",
                "json_schema": { "name": schema.name, "schema": schema.schema, "strict": true },
            });
        }
        let completion: Completion = self.post("/chat/completions", &body)?;
        let text = completion
            .choices
            .into_iter()
            .next()
            .and_then(|c| c.message.content)
            .ok_or_else(|| Error::BadReply("no message in the answer".into()))?;
        let usage = usage(completion.usage, &body, text.len());
        Ok(ChatReply { text, usage })
    }

    fn embed(&self, model: &str, inputs: &[String]) -> Result<Embeddings> {
        let body = json!({ "model": model, "input": inputs });
        let list: EmbeddingList = self.post("/embeddings", &body)?;
        let usage = usage(list.usage, &body, 0);
        let mut vectors = vec![None; inputs.len()];
        for entry in list.data {
            let slot = vectors
                .get_mut(entry.index)
                .ok_or_else(|| Error::BadReply("an embedding for an input not sent".into()))?;
            *slot = Some(entry.embedding);
        }
        let vectors = vectors
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| Error::BadReply("an input has no embedding".into()))?;
        Ok(Embeddings { vectors, usage })
    }
}
