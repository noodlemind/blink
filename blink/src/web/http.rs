use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde::Serialize;

const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
const WORKER_COUNT: usize = 8;

#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub method: String,
    pub path: String,
    pub raw_query: String,
    pub query: Vec<(String, String)>,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

impl HttpRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }

    pub fn query_param(&self, key: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    pub fn cookie(&self, name: &str) -> Option<&str> {
        let raw = self.header("cookie")?;
        for pair in raw.split(';') {
            let trimmed = pair.trim();
            if let Some((k, v)) = trimmed.split_once('=') {
                if k.trim() == name {
                    return Some(v.trim());
                }
            }
        }
        None
    }
}

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub reason: &'static str,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn new(status: u16, reason: &'static str, content_type: &str, body: Vec<u8>) -> Self {
        Self {
            status,
            reason,
            headers: vec![("Content-Type".to_string(), content_type.to_string())],
            body,
        }
    }

    pub fn html(status: u16, body: String) -> Self {
        Self::new(
            status,
            reason_phrase(status),
            "text/html; charset=utf-8",
            body.into_bytes(),
        )
    }

    pub fn asset(content_type: &str, body: &'static str) -> Self {
        let mut resp = Self::new(200, "OK", content_type, body.as_bytes().to_vec());
        resp.set_header("Cache-Control", "no-store");
        resp
    }

    pub fn json<T: Serialize>(status: u16, payload: &T) -> Self {
        let bytes = serde_json::to_vec(payload)
            .unwrap_or_else(|_| br#"{"ok":false,"error":{"code":"E_SERIALIZE"}}"#.to_vec());
        let mut resp = Self::new(
            status,
            reason_phrase(status),
            "application/json; charset=utf-8",
            bytes,
        );
        resp.set_header("Cache-Control", "no-store");
        resp
    }

    pub fn error_json(
        status: u16,
        code: &str,
        message: &str,
        data: Option<serde_json::Value>,
    ) -> Self {
        let payload = serde_json::json!({
            "ok": false,
            "error": {
                "code": code,
                "message": message,
            },
            "data": data,
        });
        Self::json(status, &payload)
    }

    pub fn redirect(location: &str) -> Self {
        let mut resp = Self::new(
            302,
            "Found",
            "text/plain; charset=utf-8",
            b"Redirecting".to_vec(),
        );
        resp.set_header("Location", location);
        resp.set_header("Cache-Control", "no-store");
        resp
    }

    pub fn empty(status: u16) -> Self {
        Self {
            status,
            reason: reason_phrase(status),
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    pub fn set_header(&mut self, name: impl Into<String>, value: impl Into<String>) {
        let name_str = name.into();
        let val_str = value.into();
        if let Some((_, existing)) = self
            .headers
            .iter_mut()
            .find(|(k, _)| k.eq_ignore_ascii_case(&name_str))
        {
            *existing = val_str;
        } else {
            self.headers.push((name_str, val_str));
        }
    }

    pub fn add_header(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.headers.push((name.into(), value.into()));
    }
}

pub fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        302 => "Found",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        _ => "Unknown",
    }
}

pub struct ServerHandle {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    accept_thread: Option<JoinHandle<()>>,
    workers: Vec<JoinHandle<()>>,
}

impl ServerHandle {
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Poke listener so accept unblocks promptly if blocking.
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(100));
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn spawn_http_server<F>(listener: TcpListener, handler: Arc<F>) -> io::Result<ServerHandle>
where
    F: Fn(&HttpRequest) -> HttpResponse + Send + Sync + 'static,
{
    let addr = listener.local_addr()?;
    #[cfg(unix)]
    listener.set_nonblocking(true)?;
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel::<TcpStream>();
    let rx = Arc::new(Mutex::new(rx));

    let mut workers = Vec::with_capacity(WORKER_COUNT);
    for idx in 0..WORKER_COUNT {
        let rx_cloned = Arc::clone(&rx);
        let handler_cloned = Arc::clone(&handler);
        let handle = thread::Builder::new()
            .name(format!("blink-web-w{idx}"))
            .spawn(move || loop {
                let next_stream = {
                    let Ok(guard) = rx_cloned.lock() else {
                        break;
                    };
                    guard.recv()
                };
                match next_stream {
                    Ok(stream) => handle_connection(stream, handler_cloned.as_ref()),
                    Err(_) => break,
                }
            })?;
        workers.push(handle);
    }

    let stop_accept = Arc::clone(&stop);
    let accept_thread = thread::Builder::new()
        .name("blink-web-accept".to_string())
        .spawn(move || {
            while !stop_accept.load(Ordering::SeqCst) {
                if !wait_listener_readable(&listener, 50) {
                    continue;
                }
                match listener.accept() {
                    Ok((stream, _)) => {
                        if stop_accept.load(Ordering::SeqCst) {
                            break;
                        }
                        if tx.send(stream).is_err() {
                            break;
                        }
                    }
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
                    Err(_) => {
                        if stop_accept.load(Ordering::SeqCst) {
                            break;
                        }
                        thread::sleep(Duration::from_millis(20));
                    }
                }
            }
            drop(tx);
        })?;

    Ok(ServerHandle {
        addr,
        stop,
        accept_thread: Some(accept_thread),
        workers,
    })
}

#[cfg(unix)]
fn wait_listener_readable(listener: &TcpListener, timeout_ms: i32) -> bool {
    use std::os::unix::io::AsRawFd;
    let mut pfd = libc::pollfd {
        fd: listener.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
    rc > 0 && (pfd.revents & libc::POLLIN) != 0
}

#[cfg(not(unix))]
fn wait_listener_readable(_listener: &TcpListener, _timeout_ms: i32) -> bool {
    true
}

fn handle_connection<F>(stream: TcpStream, handler: &F)
where
    F: Fn(&HttpRequest) -> HttpResponse,
{
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

    let Ok(writer) = stream.try_clone() else {
        return;
    };
    process_http_exchange(stream, writer, handler);
}

pub fn process_http_exchange<R: Read, W: Write, F>(reader: R, mut writer: W, handler: &F)
where
    F: Fn(&HttpRequest) -> HttpResponse,
{
    let (suppress_body, resp) = match read_request(reader) {
        Ok(Some(req)) => (req.method == "HEAD", handler(&req)),
        Ok(None) => return,
        Err(ParseError::TooLargeHeaders) => (
            false,
            HttpResponse::error_json(
                431,
                "E_HEADERS_TOO_LARGE",
                "request headers exceed limit",
                None,
            ),
        ),
        Err(ParseError::TooLargeBody) => (
            false,
            HttpResponse::error_json(413, "E_BODY_TOO_LARGE", "request body exceeds 2 MiB", None),
        ),
        Err(ParseError::BadRequest(msg)) => (
            false,
            HttpResponse::error_json(400, "E_BAD_REQUEST", &msg, None),
        ),
        Err(ParseError::Io) => return,
    };

    let _ = write_response(&mut writer, &resp, suppress_body);
}

enum ParseError {
    TooLargeHeaders,
    TooLargeBody,
    BadRequest(String),
    Io,
}

const SINGLE_VALUE_HEADERS: [&str; 7] = [
    "host",
    "content-length",
    "origin",
    "sec-fetch-site",
    "sec-fetch-mode",
    "sec-fetch-dest",
    "authorization",
];

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    buf: &mut String,
    limit: usize,
) -> Result<usize, ParseError> {
    buf.clear();
    let mut limited = reader.take((limit.saturating_add(1)) as u64);
    let n = limited.read_line(buf).map_err(|_| ParseError::Io)?;
    if n > limit {
        return Err(ParseError::TooLargeHeaders);
    }
    Ok(n)
}

fn read_request<R: Read>(input: R) -> Result<Option<HttpRequest>, ParseError> {
    let mut reader = BufReader::new(input);
    let mut request_line = String::new();
    let n = read_bounded_line(&mut reader, &mut request_line, MAX_HEADER_BYTES)?;
    if n == 0 {
        return Ok(None);
    }
    let trimmed_line = request_line.trim_end_matches(['\r', '\n']);
    if trimmed_line.is_empty() {
        return Ok(None);
    }
    let mut parts = trimmed_line.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| ParseError::BadRequest("missing HTTP method".into()))?
        .to_ascii_uppercase();
    let target = parts
        .next()
        .ok_or_else(|| ParseError::BadRequest("missing request target".into()))?;
    let version = parts
        .next()
        .ok_or_else(|| ParseError::BadRequest("missing HTTP version".into()))?;
    if parts.next().is_some() || !version.starts_with("HTTP/1.") {
        return Err(ParseError::BadRequest(
            "unsupported HTTP request line".into(),
        ));
    }

    let (raw_path, raw_query) = match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target, ""),
    };
    let path = percent_decode(raw_path, false)
        .ok_or_else(|| ParseError::BadRequest("invalid URL path encoding".into()))?;
    let query = parse_query(raw_query);

    let mut total_header_bytes = n;
    let mut headers: HashMap<String, String> = HashMap::new();
    let mut line = String::new();
    loop {
        let remaining = MAX_HEADER_BYTES.saturating_sub(total_header_bytes);
        let read_bytes = read_bounded_line(&mut reader, &mut line, remaining)?;
        if read_bytes == 0 {
            return Err(ParseError::BadRequest("unexpected EOF in headers".into()));
        }
        total_header_bytes = total_header_bytes.saturating_add(read_bytes);
        if total_header_bytes > MAX_HEADER_BYTES {
            return Err(ParseError::TooLargeHeaders);
        }
        let clean = line.trim_end_matches(['\r', '\n']);
        if clean.is_empty() {
            break;
        }
        let (name, value) = clean
            .split_once(':')
            .ok_or_else(|| ParseError::BadRequest("malformed header".into()))?;
        let key = name.trim().to_ascii_lowercase();
        if key.is_empty() {
            return Err(ParseError::BadRequest("empty header name".into()));
        }
        let val = value.trim().to_string();
        if key == "cookie" {
            headers
                .entry(key)
                .and_modify(|existing| {
                    existing.push_str("; ");
                    existing.push_str(&val);
                })
                .or_insert(val);
        } else if SINGLE_VALUE_HEADERS.contains(&key.as_str()) && headers.contains_key(&key) {
            return Err(ParseError::BadRequest(format!("duplicate {key} header")));
        } else {
            headers.insert(key, val);
        }
    }

    if headers
        .get("transfer-encoding")
        .is_some_and(|te| !te.is_empty())
    {
        return Err(ParseError::BadRequest(
            "chunked transfer-encoding is not supported".into(),
        ));
    }

    let content_length = match headers.get("content-length") {
        Some(raw_len) => {
            let parsed = raw_len
                .trim()
                .parse::<usize>()
                .map_err(|_| ParseError::BadRequest("invalid Content-Length".into()))?;
            if parsed > MAX_BODY_BYTES {
                return Err(ParseError::TooLargeBody);
            }
            parsed
        }
        None => 0,
    };

    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader
            .read_exact(&mut body)
            .map_err(|_| ParseError::BadRequest("incomplete request body".into()))?;
    }

    Ok(Some(HttpRequest {
        method,
        path,
        raw_query: raw_query.to_string(),
        query,
        headers,
        body,
    }))
}

fn write_response<W: Write>(
    stream: &mut W,
    resp: &HttpResponse,
    suppress_body: bool,
) -> io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n",
        resp.status,
        resp.reason,
        resp.body.len()
    );
    for (name, value) in &resp.headers {
        let safe_name = name.replace(['\r', '\n'], "");
        let safe_val = value.replace(['\r', '\n'], "");
        head.push_str(&safe_name);
        head.push_str(": ");
        head.push_str(&safe_val);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    if !suppress_body && !resp.body.is_empty() {
        stream.write_all(&resp.body)?;
    }
    stream.flush()
}

fn parse_query(raw: &str) -> Vec<(String, String)> {
    if raw.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for pair in raw.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k_raw, v_raw) = pair.split_once('=').unwrap_or((pair, ""));
        if let (Some(k), Some(v)) = (percent_decode(k_raw, true), percent_decode(v_raw, true)) {
            out.push((k, v));
        }
    }
    out
}

fn percent_decode(input: &str, plus_as_space: bool) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' if plus_as_space => {
                out.push(b' ');
                i += 1;
            }
            b'%' => {
                if i + 2 >= bytes.len() {
                    return None;
                }
                let hi = hex_nibble(bytes[i + 1])?;
                let lo = hex_nibble(bytes[i + 2])?;
                out.push((hi << 4) | lo);
                i += 3;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
