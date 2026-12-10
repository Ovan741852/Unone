//! The panel's loopback HTTP server: its static page and scripts, and
//! POST /request forwarded to the event loop. Same origin only, with bounded
//! headers and bodies.
use serde_json::Value;
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::TcpStream,
    sync::mpsc,
    time::{Duration, Instant},
};

use super::{Pending, failure};

/// Answer one connection. Errors only mean the socket failed; every refusal
/// is an HTTP status.
pub(super) fn serve(
    socket: &mut TcpStream,
    origin: &str,
    tx: &mpsc::SyncSender<Pending>,
    proxy: &winit::event_loop::EventLoopProxy<()>,
) -> std::io::Result<()> {
    // Windows accepted sockets inherit the listener's nonblocking mode.
    socket.set_nonblocking(false)?;
    socket.set_read_timeout(Some(Duration::from_secs(3)))?;
    socket.set_write_timeout(Some(Duration::from_secs(3)))?;
    let mut bytes = Vec::new();
    let Some(split) = read_header(socket, &mut bytes)? else {
        return Ok(());
    };
    let head = Head::parse(&bytes[..split]);
    const TEXT: &str = "text/plain";
    if !head.same_origin(origin) {
        return respond(socket, "403 Forbidden", TEXT, b"Loopback same-origin access only");
    }
    if head.method == "GET" {
        return match static_file(&head.path) {
            Some((mime, data)) => respond(socket, "200 OK", mime, data),
            None => respond(socket, "404 Not Found", TEXT, b"Not found"),
        };
    }
    if !head.is_json_post() {
        return respond(socket, "400 Bad Request", TEXT, b"POST /request with JSON required");
    }
    let length = head.content_length();
    if length == 0 || length > 65536 {
        return respond(socket, "413 Payload Too Large", TEXT, b"JSON body must be 1..65536 bytes");
    }
    if !read_body(socket, &mut bytes, split + length)? {
        return Ok(());
    }
    let request = match serde_json::from_slice(&bytes[split..split + length]) {
        Ok(v) => v,
        Err(_) => return respond(socket, "400 Bad Request", TEXT, b"Invalid JSON"),
    };
    let Some(result) = forward(tx, proxy, request) else {
        return respond(socket, "503 Service Unavailable", TEXT, b"Command queue full");
    };
    respond(socket, "200 OK", "application/json", &serde_json::to_vec(&result).unwrap())
}

fn respond(socket: &mut TcpStream, status: &str, mime: &str, body: &[u8]) -> std::io::Result<()> {
    write!(
        socket,
        "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\r\n",
        body.len()
    )?;
    socket.write_all(body)
}

/// Read until the blank line that ends the header; returns where the body
/// starts. None when the peer closed first, or when the header was too long
/// and was answered with 413.
fn read_header(socket: &mut TcpStream, bytes: &mut Vec<u8>) -> std::io::Result<Option<usize>> {
    let mut chunk = [0u8; 4096];
    loop {
        if bytes.len() > 16384 {
            respond(
                socket,
                "413 Payload Too Large",
                "text/plain",
                b"Header limit",
            )?;
            return Ok(None);
        }
        let n = socket.read(&mut chunk)?;
        if n == 0 {
            return Ok(None);
        }
        bytes.extend_from_slice(&chunk[..n]);
        if let Some(pos) = bytes.windows(4).position(|v| v == b"\r\n\r\n") {
            return Ok(Some(pos + 4));
        }
    }
}

/// Read until `bytes` holds `end` bytes; false when the peer closed first.
fn read_body(socket: &mut TcpStream, bytes: &mut Vec<u8>, end: usize) -> std::io::Result<bool> {
    let mut chunk = [0u8; 4096];
    while bytes.len() < end {
        let n = socket.read(&mut chunk)?;
        if n == 0 {
            return Ok(false);
        }
        bytes.extend_from_slice(&chunk[..n]);
    }
    Ok(true)
}

/// The request line and headers (names lowercased).
struct Head {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
}

impl Head {
    fn parse(bytes: &[u8]) -> Self {
        let header = String::from_utf8_lossy(bytes).to_string();
        let mut lines = header.lines();
        let request = lines.next().unwrap_or("");
        let mut parts = request.split_whitespace();
        let method = parts.next().unwrap_or("").to_string();
        let path = parts.next().unwrap_or("").to_string();
        let headers = lines
            .filter_map(|line| {
                line.split_once(':')
                    .map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_string()))
            })
            .collect();
        Self { method, path, headers }
    }

    /// Host names this server, and Origin, when sent, is this server too.
    fn same_origin(&self, origin: &str) -> bool {
        self.headers.get("host").map(String::as_str) == Some(origin.trim_start_matches("http://"))
            && self.headers.get("origin").is_none_or(|v| v == origin)
    }

    fn is_json_post(&self) -> bool {
        self.method == "POST"
            && self.path == "/request"
            && self
                .headers
                .get("content-type")
                .is_some_and(|v| v.starts_with("application/json"))
            && !self.headers.contains_key("transfer-encoding")
    }

    fn content_length(&self) -> usize {
        self.headers
            .get("content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0)
    }
}

/// The panel's page and scripts, built into the CLI.
fn static_file(path: &str) -> Option<(&'static str, &'static [u8])> {
    match path {
        "/" => Some((
            "text/html; charset=utf-8",
            include_bytes!("../../../../../web/developer/native.html"),
        )),
        "/native.js" => Some((
            "text/javascript",
            include_bytes!("../../../../../web/developer/native.js"),
        )),
        "/api.js" => Some((
            "text/javascript",
            include_bytes!("../../../../../web/developer/api.js"),
        )),
        "/asset-usages.js" => Some((
            "text/javascript",
            include_bytes!("../../../../../web/developer/asset-usages.js"),
        )),
        "/panel.js" => Some((
            "text/javascript",
            include_bytes!("../../../../../web/developer/panel.js"),
        )),
        "/panel.css" => Some((
            "text/css",
            include_bytes!("../../../../../web/developer/panel.css"),
        )),
        _ => None,
    }
}

/// Queue the request for the event loop and wake it; then wait for the
/// reply. None when the queue is full.
fn forward(
    tx: &mpsc::SyncSender<Pending>,
    proxy: &winit::event_loop::EventLoopProxy<()>,
    request: Value,
) -> Option<Value> {
    let (reply, result) = mpsc::sync_channel(1);
    let deadline = Instant::now() + Duration::from_secs(3);
    if tx
        .try_send(Pending {
            request,
            reply,
            deadline,
        })
        .is_err()
    {
        return None;
    }
    let _ = proxy.send_event(());
    Some(
        result
            .recv_timeout(Duration::from_secs(4))
            .unwrap_or_else(|_| failure("NATIVE_UNAVAILABLE", "Native event loop is not responding")),
    )
}
