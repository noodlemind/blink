use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::Serialize;

const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
const WORKER_COUNT: usize = 8;
const CONNECTION_QUEUE_CAPACITY: usize = 64;
const REQUEST_DEADLINE: Duration = Duration::from_secs(10);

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
        408 => "Request Timeout",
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
    let (tx, rx) = mpsc::sync_channel::<TcpStream>(CONNECTION_QUEUE_CAPACITY);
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
                    Ok(stream) => {
                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            handle_connection(stream, handler_cloned.as_ref());
                        }));
                    }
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
                        match tx.try_send(stream) {
                            Ok(()) => {}
                            Err(mpsc::TrySendError::Full(rejected)) => {
                                drop(rejected);
                            }
                            Err(mpsc::TrySendError::Disconnected(_)) => break,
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
        Ok(Some(req)) => {
            let suppress = req.method == "HEAD";
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handler(&req)));
            let resp = match result {
                Ok(resp) => resp,
                Err(_) => {
                    HttpResponse::error_json(500, "E_INTERNAL", "internal server error", None)
                }
            };
            (suppress, resp)
        }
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
        Err(ParseError::Timeout) => (
            false,
            HttpResponse::error_json(408, "E_TIMEOUT", "request timed out", None),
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
    Timeout,
    BadRequest(String),
    Io,
}

const SINGLE_VALUE_HEADERS: [&str; 8] = [
    "host",
    "content-length",
    "transfer-encoding",
    "origin",
    "sec-fetch-site",
    "sec-fetch-mode",
    "sec-fetch-dest",
    "authorization",
];

fn is_http_token_byte(b: u8) -> bool {
    matches!(
        b,
        b'!' | b'#'
            | b'$'
            | b'%'
            | b'&'
            | b'\''
            | b'*'
            | b'+'
            | b'-'
            | b'.'
            | b'^'
            | b'_'
            | b'`'
            | b'|'
            | b'~'
            | b'0'..=b'9'
            | b'A'..=b'Z'
            | b'a'..=b'z'
    )
}

fn map_read_io_err(err: &io::Error) -> ParseError {
    match err.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => ParseError::Timeout,
        io::ErrorKind::InvalidData => {
            ParseError::BadRequest("invalid UTF-8 in HTTP request".into())
        }
        _ => ParseError::Io,
    }
}

fn read_bounded_line_bytes<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    limit: usize,
) -> Result<usize, ParseError> {
    buf.clear();
    let mut limited = reader.take((limit.saturating_add(1)) as u64);
    let n = limited
        .read_until(b'\n', buf)
        .map_err(|err| map_read_io_err(&err))?;
    if n > limit {
        return Err(ParseError::TooLargeHeaders);
    }
    Ok(n)
}

fn read_request<R: Read>(input: R) -> Result<Option<HttpRequest>, ParseError> {
    let deadline = Instant::now() + REQUEST_DEADLINE;
    let mut reader = BufReader::new(input);
    let mut raw_line = Vec::with_capacity(256);
    let n = read_bounded_line_bytes(&mut reader, &mut raw_line, MAX_HEADER_BYTES)?;
    if n == 0 {
        return Ok(None);
    }
    if Instant::now() > deadline {
        return Err(ParseError::Timeout);
    }
    let request_line = std::str::from_utf8(&raw_line)
        .map_err(|_| ParseError::BadRequest("invalid UTF-8 in request line".into()))?;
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
    if parts.next().is_some() || !matches!(version, "HTTP/1.0" | "HTTP/1.1") {
        return Err(ParseError::BadRequest(
            "unsupported HTTP request line".into(),
        ));
    }

    let (raw_path, raw_query_slice) = match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target, ""),
    };
    let path = percent_decode(raw_path, false)
        .ok_or_else(|| ParseError::BadRequest("invalid URL path encoding".into()))?;
    let query = parse_query(raw_query_slice)?;
    let raw_query = raw_query_slice.to_string();

    let mut total_header_bytes = n;
    let mut headers: HashMap<String, String> = HashMap::new();
    loop {
        if Instant::now() > deadline {
            return Err(ParseError::Timeout);
        }
        let remaining = MAX_HEADER_BYTES.saturating_sub(total_header_bytes);
        let read_bytes = read_bounded_line_bytes(&mut reader, &mut raw_line, remaining)?;
        if read_bytes == 0 {
            return Err(ParseError::BadRequest("unexpected EOF in headers".into()));
        }
        total_header_bytes = total_header_bytes.saturating_add(read_bytes);
        if total_header_bytes > MAX_HEADER_BYTES {
            return Err(ParseError::TooLargeHeaders);
        }
        let line = std::str::from_utf8(&raw_line)
            .map_err(|_| ParseError::BadRequest("invalid UTF-8 in HTTP headers".into()))?;
        let clean = line.trim_end_matches(['\r', '\n']);
        if clean.is_empty() {
            break;
        }
        let (name, value) = clean
            .split_once(':')
            .ok_or_else(|| ParseError::BadRequest("malformed header".into()))?;
        if name.is_empty() || !name.bytes().all(is_http_token_byte) {
            return Err(ParseError::BadRequest("invalid header name".into()));
        }
        let key = name.to_ascii_lowercase();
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

    if headers.contains_key("transfer-encoding") {
        return Err(ParseError::BadRequest(
            "transfer-encoding is not supported".into(),
        ));
    }

    let content_length = match headers.get("content-length") {
        Some(raw_len) => {
            let trimmed = raw_len.trim();
            if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
                return Err(ParseError::BadRequest("invalid Content-Length".into()));
            }
            let parsed = trimmed
                .parse::<usize>()
                .map_err(|_| ParseError::TooLargeBody)?;
            if parsed > MAX_BODY_BYTES {
                return Err(ParseError::TooLargeBody);
            }
            parsed
        }
        None => 0,
    };

    let mut body = Vec::with_capacity(content_length.min(16 * 1024));
    if content_length > 0 {
        let mut remaining = content_length;
        let mut chunk = [0u8; 8192];
        while remaining > 0 {
            if Instant::now() > deadline {
                return Err(ParseError::Timeout);
            }
            let to_read = remaining.min(chunk.len());
            let read_n = reader.read(&mut chunk[..to_read]).map_err(|err| {
                if matches!(
                    err.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) {
                    ParseError::Timeout
                } else {
                    ParseError::BadRequest("incomplete request body".into())
                }
            })?;
            if read_n == 0 {
                return Err(ParseError::BadRequest("incomplete request body".into()));
            }
            body.extend_from_slice(&chunk[..read_n]);
            remaining -= read_n;
        }
    }

    Ok(Some(HttpRequest {
        method,
        path,
        raw_query,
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
    let mut head = format!("HTTP/1.1 {} {}\r\n", resp.status, resp.reason);
    if resp.status != 204 {
        use std::fmt::Write as _;
        let _ = write!(head, "Content-Length: {}\r\n", resp.body.len());
    }
    head.push_str("Connection: close\r\n");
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
    if !suppress_body && resp.status != 204 && !resp.body.is_empty() {
        stream.write_all(&resp.body)?;
    }
    stream.flush()
}

fn parse_query(raw: &str) -> Result<Vec<(String, String)>, ParseError> {
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for pair in raw.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k_raw, v_raw) = pair.split_once('=').unwrap_or((pair, ""));
        let k = percent_decode(k_raw, true)
            .ok_or_else(|| ParseError::BadRequest("invalid URL query encoding".into()))?;
        let v = percent_decode(v_raw, true)
            .ok_or_else(|| ParseError::BadRequest("invalid URL query encoding".into()))?;
        out.push((k, v));
    }
    Ok(out)
}

pub(super) fn percent_decode(input: &str, plus_as_space: bool) -> Option<String> {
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
