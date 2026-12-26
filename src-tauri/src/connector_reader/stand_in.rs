//! A local server that plays every service, for tests.

use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use serde_json::Value;
use url::Url;

use super::Reader;
use crate::connectors::ConnectorProvider;

/// A request as the service would see it. The path starts with the host it was
/// meant for.
#[derive(Clone, Debug)]
pub(crate) struct Seen {
    pub(crate) line: String,
    pub(crate) path: String,
    pub(crate) query: Vec<(String, String)>,
    pub(crate) head: String,
    pub(crate) body: String,
}

impl Seen {
    pub(crate) fn parameter(&self, name: &str) -> &str {
        self.query
            .iter()
            .find(|(key, _)| key == name)
            .map_or("", |(_, value)| value)
    }

    pub(crate) fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_default()
    }
}

pub(crate) enum Answer {
    Json(Value),
    File(Vec<u8>),
    Refused(u16, &'static str),
    /// To this path of the same server.
    Elsewhere(&'static str),
}

pub(crate) struct Service {
    pub(crate) address: String,
    pub(crate) seen: Arc<Mutex<Vec<Seen>>>,
}

impl Service {
    pub(crate) fn start(answer: impl Fn(&Seen) -> Answer + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (all, own) = (seen.clone(), address.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut raw = Vec::new();
                let mut buffer = [0; 4096];
                let (head, body) = loop {
                    let count = stream.read(&mut buffer).unwrap_or(0);
                    raw.extend_from_slice(&buffer[..count]);
                    let text = String::from_utf8_lossy(&raw).into_owned();
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let length = head
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .and_then(|length| length.trim().parse().ok())
                            })
                            .unwrap_or(0);
                        if body.len() >= length || count == 0 {
                            break (head.to_string(), body.to_string());
                        }
                    }
                    if count == 0 {
                        break (text, String::new());
                    }
                };
                let line = head.lines().next().unwrap_or_default().to_string();
                let target = line.split(' ').nth(1).unwrap_or("/").to_string();
                let Ok(url) = Url::parse(&format!("{own}{target}")) else {
                    continue;
                };
                let request = Seen {
                    line,
                    path: url.path().to_string(),
                    query: url.query_pairs().into_owned().collect(),
                    head,
                    body,
                };
                all.lock().unwrap().push(request.clone());
                let (status, more, body) = match answer(&request) {
                    Answer::Json(body) => (200, String::new(), body.to_string().into_bytes()),
                    Answer::File(body) => (200, String::new(), body),
                    Answer::Refused(status, body) => (status, String::new(), body.into()),
                    Answer::Elsewhere(path) => (302, format!("Location: {own}{path}\r\n"), vec![]),
                };
                let length = body.len();
                let _ = stream.write_all(
                    format!("HTTP/1.1 {status} X\r\n{more}Content-Length: {length}\r\nConnection: close\r\n\r\n")
                        .as_bytes(),
                );
                let _ = stream.write_all(&body);
            }
        });
        Self { address, seen }
    }

    /// One that has these answers, by the end of the path.
    pub(crate) fn with(answers: Vec<(&'static str, Value)>) -> Self {
        Self::start(move |request| {
            answers
                .iter()
                .find(|(end, _)| request.path.ends_with(end))
                .map_or(Answer::Refused(404, "no such thing"), |(_, answer)| {
                    Answer::Json(answer.clone())
                })
        })
    }

    pub(crate) fn reader(&self, provider: ConnectorProvider) -> Reader {
        Reader::of_stand_in(provider, &self.address)
    }

    pub(crate) fn seen(&self, end: &str) -> Seen {
        let seen = self.seen.lock().unwrap();
        let found = seen.iter().find(|request| request.path.ends_with(end));
        found
            .unwrap_or_else(|| panic!("nothing asked for {end}: {seen:#?}"))
            .clone()
    }
}
