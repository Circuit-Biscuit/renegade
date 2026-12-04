//! `OpenAiCompat` against a stub server on this computer that answers with the recorded
//! answers in `tests/fixtures/ai/` (no network, no model).

#![allow(clippy::unwrap_used)] // a test file: its helpers may unwrap too

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::thread;

use renegade_ai::{AiProvider, ChatRequest, Error, Message, OpenAiCompat, Schema, Usage};
use serde_json::{Value, json};

fn fixture(name: &str) -> String {
    let path = format!(
        "{}/../../tests/fixtures/ai/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(path).unwrap()
}

/// What the stub was sent: the request line, the headers (lower-cased names) and the body.
struct Sent {
    line: String,
    headers: Vec<(String, String)>,
    body: Value,
}

impl Sent {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

/// Answers one request with `status` and `body`; returns its base address and what it was sent.
fn stub(status: u16, body: String) -> (String, mpsc::Receiver<Sent>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let mut headers = Vec::new();
        loop {
            let mut header = String::new();
            reader.read_line(&mut header).unwrap();
            let header = header.trim_end();
            if header.is_empty() {
                break;
            }
            let (name, value) = header.split_once(':').unwrap();
            headers.push((name.to_ascii_lowercase(), value.trim().to_owned()));
        }
        let length = headers
            .iter()
            .find(|(n, _)| n == "content-length")
            .map_or(0, |(_, v)| v.parse().unwrap());
        let mut sent = vec![0; length];
        reader.read_exact(&mut sent).unwrap();
        let mut stream = stream;
        write!(
            stream,
            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let body = if sent.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&sent).unwrap()
        };
        tx.send(Sent {
            line: line.trim_end().to_owned(),
            headers,
            body,
        })
        .unwrap();
    });
    (base, rx)
}

#[test]
fn the_model_list_of_a_local_server() {
    let (base, sent) = stub(200, fixture("models.json"));
    let provider = OpenAiCompat::new(&base, None).unwrap();
    let ids: Vec<_> = provider
        .models()
        .unwrap()
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(ids, ["small-chat:3b", "mid-chat:8b", "embedder:latest"]);
    let sent = sent.recv().unwrap();
    assert_eq!(sent.line, "GET /v1/models HTTP/1.1");
    assert_eq!(sent.header("authorization"), None);
}

#[test]
fn a_chat_asks_for_the_schema_and_reads_the_answer_and_its_usage() {
    let (base, sent) = stub(200, fixture("chat.json"));
    let provider = OpenAiCompat::new(&format!("{base}/"), Some("test-key".into())).unwrap();
    let schema = json!({ "type": "object", "properties": { "selectors": { "type": "array" } } });
    let reply = provider
        .chat(&ChatRequest {
            model: "mid-chat:8b".into(),
            messages: vec![Message::system("Answer in JSON."), Message::user("<page>")],
            schema: Some(Schema {
                name: "fix".into(),
                schema: schema.clone(),
            }),
        })
        .unwrap();
    assert_eq!(reply.text, r#"{"selectors":[".ad-slot"]}"#);
    assert_eq!(
        reply.usage,
        Usage {
            input_tokens: 412,
            output_tokens: 17
        }
    );

    let sent = sent.recv().unwrap();
    assert_eq!(sent.line, "POST /v1/chat/completions HTTP/1.1");
    assert_eq!(sent.header("authorization"), Some("Bearer test-key"));
    assert_eq!(
        sent.body,
        json!({
            "model": "mid-chat:8b",
            "messages": [
                { "role": "system", "content": "Answer in JSON." },
                { "role": "user", "content": "<page>" },
            ],
            "stream": false,
            "response_format": {
                "type": "json_schema",
                "json_schema": { "name": "fix", "schema": schema, "strict": true },
            },
        })
    );
}

#[test]
fn embeddings_come_back_in_the_inputs_order() {
    let (base, sent) = stub(200, fixture("embeddings.json"));
    let provider = OpenAiCompat::new(&base, None).unwrap();
    let inputs = ["first".to_owned(), "second".to_owned()];
    let embeddings = provider.embed("embedder:latest", &inputs).unwrap();
    assert_eq!(
        embeddings.vectors,
        [vec![0.1, 0.2, 0.3], vec![0.5, -0.25, 0.125]]
    );
    assert_eq!(embeddings.usage.input_tokens, 6);
    let sent = sent.recv().unwrap();
    assert_eq!(
        sent.body,
        json!({ "model": "embedder:latest", "input": ["first", "second"] })
    );
}

#[test]
fn an_embedding_missing_for_an_input_is_a_bad_reply() {
    let (base, _sent) = stub(200, fixture("embeddings.json"));
    let provider = OpenAiCompat::new(&base, None).unwrap();
    let inputs = ["a".to_owned(), "b".to_owned(), "c".to_owned()];
    assert!(matches!(
        provider.embed("embedder:latest", &inputs),
        Err(Error::BadReply(_))
    ));
}

#[test]
fn an_answer_without_usage_is_counted_at_about_four_bytes_a_token() {
    let (base, _sent) = stub(
        200,
        r#"{"choices":[{"message":{"content":"twelve bytes"}}]}"#.into(),
    );
    let provider = OpenAiCompat::new(&base, None).unwrap();
    let request = ChatRequest {
        model: "m".into(),
        messages: vec![Message::user("hi")],
        schema: None,
    };
    let usage = provider.chat(&request).unwrap().usage;
    assert_eq!(usage.output_tokens, 3);
    assert!(usage.input_tokens > 0);
}

#[test]
fn errors_from_the_server() {
    let (base, _sent) = stub(401, r#"{"error":{"message":"bad key"}}"#.into());
    let provider = OpenAiCompat::new(&base, Some("wrong".into())).unwrap();
    assert!(matches!(provider.models(), Err(Error::Status(401))));

    let (base, _sent) = stub(200, "<html>not an API</html>".into());
    let provider = OpenAiCompat::new(&base, None).unwrap();
    assert!(matches!(provider.models(), Err(Error::BadReply(_))));

    let (base, _sent) = stub(200, r#"{"choices":[]}"#.into());
    let provider = OpenAiCompat::new(&base, None).unwrap();
    let request = ChatRequest {
        model: "m".into(),
        messages: vec![Message::user("hi")],
        schema: None,
    };
    assert!(matches!(provider.chat(&request), Err(Error::BadReply(_))));
}

#[test]
fn only_servers_on_this_computer_are_reached() {
    for base in [
        "http://localhost:1234/v1",
        "http://127.0.0.1:11434/v1",
        "http://[::1]:8080/v1",
    ] {
        assert!(OpenAiCompat::new(base, Some("k".into())).is_ok());
    }
    for base in [
        "https://api.example/v1",
        "http://192.168.1.20:11434/v1",
        "http://localhost.example/v1",
        "file:///v1",
        "not an address",
        "ftp://127.0.0.1/",
        "https://127.0.0.1:1234/v1",
    ] {
        assert!(
            matches!(OpenAiCompat::new(base, None), Err(Error::BadAddress(_))),
            "{base}"
        );
    }
}

#[test]
fn the_key_is_not_in_debug_output() {
    let provider = OpenAiCompat::new("http://127.0.0.1:1234/v1", Some("sk-secret".into())).unwrap();
    assert!(!format!("{provider:?}").contains("sk-secret"));
}
