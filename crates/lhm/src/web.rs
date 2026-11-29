//! Optional read-only web page with the sensor values.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::json;

use crate::config::{Units, Web};
use crate::engine::Snapshot;
use crate::prefs::Prefs;
use crate::scene;

const PAGE: &str = include_str!("web.html");
const MAX_CLIENTS: usize = 16;
const MAX_REQUEST: u64 = 16 * 1024;

pub struct Server {
    settings: Web,
    data: Arc<Mutex<String>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Server {
    pub fn start(settings: &Web) -> Result<Self, String> {
        let address = (settings.address.as_str(), settings.port);
        let fail = |e: std::io::Error| {
            format!("cannot listen on {}:{}: {e}", settings.address, settings.port)
        };
        let listener = TcpListener::bind(address).map_err(fail)?;
        // Polled, so the thread can notice that it should stop.
        listener.set_nonblocking(true).map_err(fail)?;
        let data = Arc::new(Mutex::new("{}".to_owned()));
        let stop = Arc::new(AtomicBool::new(false));
        let auth = (!settings.user.is_empty() && !settings.password.is_empty())
            .then(|| base64(format!("{}:{}", settings.user, settings.password).as_bytes()));
        let thread = std::thread::spawn({
            let (data, stop) = (data.clone(), stop.clone());
            move || accept_loop(&listener, &data, &stop, auth)
        });
        Ok(Self { settings: settings.clone(), data, stop, thread: Some(thread) })
    }

    pub fn settings(&self) -> &Web {
        &self.settings
    }

    pub fn publish(&self, json: String) {
        if let Ok(mut data) = self.data.lock() {
            *data = json;
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Free the port before a restart tries to bind it again.
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The document served as `/data.json`.
pub fn data_json(snapshot: &Snapshot, prefs: &Prefs, units: Units) -> String {
    let groups: Vec<_> = snapshot
        .groups
        .iter()
        .filter(|g| !prefs.group_hidden(g))
        .map(|g| {
            let sensors: Vec<_> = g
                .sensors
                .iter()
                .filter(|s| !prefs.hidden(s))
                .map(|s| {
                    let range = snapshot.range.get(&s.id).copied();
                    let show = |n: f64| scene::text(s.value.with_number(n), units);
                    json!({
                        "id": s.id,
                        "name": prefs.name(s),
                        "type": s.value.category(),
                        "value": scene::text(s.value, units),
                        "min": range.map(|r| show(r.0)),
                        "max": range.map(|r| show(r.1)),
                        "raw": s.value.number(),
                    })
                })
                .collect();
            json!({ "id": g.id, "name": prefs.group_name(g), "sensors": sensors })
        })
        .collect();
    json!({ "time": snapshot.time, "hardware": groups }).to_string()
}

fn accept_loop(
    listener: &TcpListener,
    data: &Arc<Mutex<String>>,
    stop: &AtomicBool,
    auth: Option<String>,
) {
    let clients = Arc::new(AtomicUsize::new(0));
    while !stop.load(Ordering::Relaxed) {
        let Ok((stream, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        if clients.fetch_add(1, Ordering::Relaxed) >= MAX_CLIENTS {
            clients.fetch_sub(1, Ordering::Relaxed);
            continue;
        }
        let (data, clients, auth) = (data.clone(), clients.clone(), auth.clone());
        std::thread::spawn(move || {
            let _ = handle(stream, &data, auth.as_deref());
            clients.fetch_sub(1, Ordering::Relaxed);
        });
    }
}

fn handle(stream: TcpStream, data: &Mutex<String>, auth: Option<&str>) -> std::io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new((&stream).take(MAX_REQUEST));
    let mut request = String::new();
    reader.read_line(&mut request)?;
    let mut authorized = auth.is_none();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
            break;
        }
        if let (Some(expected), Some((name, value))) = (auth, line.split_once(':'))
            && name.eq_ignore_ascii_case("authorization")
            && let Some((scheme, given)) = value.trim().split_once(' ')
            && scheme.eq_ignore_ascii_case("basic")
        {
            authorized = same(given.trim().as_bytes(), expected.as_bytes());
        }
    }
    let mut parts = request.split_whitespace();
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let path = target.split('?').next().unwrap_or("");
    let body;
    let (status, kind, text): (&str, &str, &str) = if !authorized {
        ("401 Unauthorized", "text/plain", "authentication required\n")
    } else if method != "GET" {
        ("405 Method Not Allowed", "text/plain", "only GET is supported\n")
    } else {
        match path {
            "/" | "/index.html" => ("200 OK", "text/html; charset=utf-8", PAGE),
            "/data.json" => {
                body = data.lock().map(|d| d.clone()).unwrap_or_default();
                ("200 OK", "application/json", &body)
            }
            _ => ("404 Not Found", "text/plain", "not found\n"),
        }
    };
    let challenge = if authorized { "" } else { "WWW-Authenticate: Basic realm=\"LHM\"\r\n" };
    write!(
        &stream,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n{challenge}\
         Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n{text}",
        text.len()
    )
}

/// Comparison whose duration does not depend on where the inputs differ.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let n = chunk.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - chunk.len()));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_padding() {
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
    }

    fn get(port: u16, path: &str, extra: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "GET {path} HTTP/1.1\r\nHost: x\r\n{extra}\r\n").unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    fn serves_and_authenticates() {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut web = Web { port, ..Web::default() };
        let server = Server::start(&web).unwrap();
        server.publish("{\"ok\":1}".into());
        assert!(get(port, "/data.json", "").ends_with("{\"ok\":1}"));
        assert!(get(port, "/", "").contains("<html"));
        assert!(get(port, "/../etc/passwd", "").starts_with("HTTP/1.1 404"));
        drop(server);

        web.user = "u".into();
        web.password = "p".into();
        let _server = Server::start(&web).unwrap();
        assert!(get(port, "/data.json", "").starts_with("HTTP/1.1 401"));
        assert!(get(port, "/data.json", "Authorization: Basic dTp4\r\n").starts_with("HTTP/1.1 401"));
        assert!(get(port, "/data.json", "Authorization: Basic dTpw\r\n").starts_with("HTTP/1.1 200"));
    }
}
