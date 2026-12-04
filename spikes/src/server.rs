//! A tiny HTTP/1.1 server on 127.0.0.1 (and ::1) for the spikes' test pages.
//! std only, GET and simple POST, keep-alive, optional slow chunked bodies. Not for anything real.

use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    sync::Arc,
    time::Duration,
};

pub struct Req {
    pub method: String,
    pub path: String,
    pub query: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Req {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// Value of `key` in the query string (no percent-decoding: test values are plain).
    pub fn q(&self, key: &str) -> Option<&str> {
        self.query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v)
    }
}

pub struct Resp {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// `Some((chunk_size, delay_ms))` sends the body chunked with a pause between chunks.
    pub slow: Option<(usize, u64)>,
}

impl Resp {
    pub fn new(content_type: &str, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status: 200,
            headers: vec![("Content-Type".into(), content_type.into())],
            body: body.into(),
            slow: None,
        }
    }

    pub fn html(body: impl Into<Vec<u8>>) -> Self {
        Self::new("text/html; charset=utf-8", body)
    }

    pub fn js(body: impl Into<Vec<u8>>) -> Self {
        Self::new("text/javascript; charset=utf-8", body)
    }

    pub fn json(body: impl Into<Vec<u8>>) -> Self {
        Self::new("application/json", body)
    }

    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }
}

/// Serve `handler` on `port` (0 picks a free one). Returns the port in use.
pub fn serve(port: u16, handler: impl Fn(&Req) -> Resp + Send + Sync + 'static) -> u16 {
    let handler = Arc::new(handler);
    let v4 = TcpListener::bind(("127.0.0.1", port)).expect("bind 127.0.0.1");
    let port = v4.local_addr().unwrap().port();
    // `localhost` may resolve to ::1 first; listen there too when possible.
    let v6 = TcpListener::bind(("::1", port)).ok();
    for listener in std::iter::once(v4).chain(v6) {
        let handler = handler.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let handler = handler.clone();
                std::thread::spawn(move || connection(stream, &*handler));
            }
        });
    }
    port
}

fn connection(stream: TcpStream, handler: &dyn Fn(&Req) -> Resp) {
    let _ = stream.set_nodelay(true);
    let Ok(mut out) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let method = line.split_whitespace().next().unwrap_or("GET").to_owned();
        let target = line.split_whitespace().nth(1).unwrap_or("/").to_owned();
        let (path, query) = target.split_once('?').unwrap_or((&target, ""));
        let mut headers = Vec::new();
        loop {
            let mut header = String::new();
            if reader.read_line(&mut header).unwrap_or(0) == 0 {
                return;
            }
            let header = header.trim_end();
            if header.is_empty() {
                break;
            }
            if let Some((name, value)) = header.split_once(':') {
                headers.push((name.trim().to_owned(), value.trim().to_owned()));
            }
        }
        let length = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("Content-Length"))
            .and_then(|(_, v)| v.parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = vec![0; length];
        if std::io::Read::read_exact(&mut reader, &mut body).is_err() {
            return;
        }
        let req = Req {
            method,
            path: path.to_owned(),
            query: query.to_owned(),
            headers,
            body,
        };
        if write(&mut out, handler(&req)).is_err() {
            return;
        }
    }
}

fn write(out: &mut TcpStream, resp: Resp) -> std::io::Result<()> {
    let mut head = format!("HTTP/1.1 {} OK\r\nConnection: keep-alive\r\n", resp.status);
    for (name, value) in &resp.headers {
        head += &format!("{name}: {value}\r\n");
    }
    match resp.slow {
        None => {
            head += &format!("Content-Length: {}\r\n\r\n", resp.body.len());
            out.write_all(head.as_bytes())?;
            out.write_all(&resp.body)?;
        }
        Some((size, delay_ms)) => {
            head += "Transfer-Encoding: chunked\r\n\r\n";
            out.write_all(head.as_bytes())?;
            for chunk in resp.body.chunks(size.max(1)) {
                out.write_all(format!("{:x}\r\n", chunk.len()).as_bytes())?;
                out.write_all(chunk)?;
                out.write_all(b"\r\n")?;
                out.flush()?;
                std::thread::sleep(Duration::from_millis(delay_ms));
            }
            out.write_all(b"0\r\n\r\n")?;
        }
    }
    out.flush()
}
