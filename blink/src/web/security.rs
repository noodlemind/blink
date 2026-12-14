use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use super::http::{HttpRequest, HttpResponse};

pub const SESSION_COOKIE_NAME: &str = "blink_session";

static ENTROPY_COUNTER: AtomicU64 = AtomicU64::new(1);

pub fn generate_random_hex(byte_len: usize) -> String {
    let mut buf = vec![0u8; byte_len];
    if !fill_os_random(&mut buf) {
        fill_fallback_random(&mut buf);
    }
    let mut out = String::with_capacity(byte_len * 2);
    for byte in buf {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(unix)]
fn fill_os_random(buf: &mut [u8]) -> bool {
    use std::fs::File;
    use std::io::Read;
    let Ok(mut file) = File::open("/dev/urandom") else {
        return false;
    };
    file.read_exact(buf).is_ok()
}

#[cfg(not(unix))]
fn fill_os_random(_buf: &mut [u8]) -> bool {
    false
}

fn fill_fallback_random(buf: &mut [u8]) {
    let mut offset = 0usize;
    while offset < buf.len() {
        let mut hasher = Sha256::new();
        let state = RandomState::new();
        let mut h1 = state.build_hasher();
        h1.write_u64(ENTROPY_COUNTER.fetch_add(1, Ordering::Relaxed));
        hasher.update(h1.finish().to_le_bytes());

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        hasher.update(now.to_le_bytes());
        hasher.update(std::process::id().to_le_bytes());
        hasher.update(offset.to_le_bytes());

        let digest = hasher.finalize();
        let take = (buf.len() - offset).min(digest.len());
        buf[offset..offset + take].copy_from_slice(&digest[..take]);
        offset += take;
    }
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn validate_host(host: Option<&str>, port: u16) -> bool {
    let Some(raw) = host else {
        return false;
    };
    let lower = raw.trim().to_ascii_lowercase();
    let expected_ip = format!("127.0.0.1:{port}");
    let expected_lh = format!("localhost:{port}");
    lower == expected_ip || lower == expected_lh
}

pub fn validate_fetch_metadata(req: &HttpRequest, is_api: bool) -> bool {
    let Some(site) = req.header("sec-fetch-site") else {
        return true;
    };
    let site_lower = site.trim().to_ascii_lowercase();
    if is_api {
        return matches!(site_lower.as_str(), "same-origin" | "none");
    }

    if matches!(site_lower.as_str(), "same-origin" | "none") {
        return true;
    }

    let mode = req
        .header("sec-fetch-mode")
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let dest = req
        .header("sec-fetch-dest")
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    req.method == "GET" && mode == "navigate" && dest == "document"
}

pub fn validate_origin_for_mutation(req: &HttpRequest, port: u16, via_bearer: bool) -> bool {
    if matches!(req.method.as_str(), "GET" | "HEAD") {
        return true;
    }
    if let Some(origin) = req.header("origin") {
        let lower = origin.trim().to_ascii_lowercase();
        let expected_ip = format!("http://127.0.0.1:{port}");
        let expected_lh = format!("http://localhost:{port}");
        return lower == expected_ip || lower == expected_lh;
    }
    if via_bearer {
        return true;
    }
    req.header("sec-fetch-site")
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("same-origin"))
}

pub fn has_disallowed_origin(req: &HttpRequest, port: u16) -> bool {
    if matches!(req.method.as_str(), "GET" | "HEAD") {
        return false;
    }
    let Some(origin) = req.header("origin") else {
        return false;
    };
    let lower = origin.trim().to_ascii_lowercase();
    let expected_ip = format!("http://127.0.0.1:{port}");
    let expected_lh = format!("http://localhost:{port}");
    lower != expected_ip && lower != expected_lh
}

pub fn authenticate(req: &HttpRequest, expected_token: &str) -> (bool, bool) {
    if let Some(auth) = req.header("authorization") {
        if let Some(bearer) = auth
            .strip_prefix("Bearer ")
            .or_else(|| auth.strip_prefix("bearer "))
        {
            if constant_time_eq(bearer.trim().as_bytes(), expected_token.as_bytes()) {
                return (true, true);
            }
        }
    }
    if let Some(cookie_val) = req.cookie(SESSION_COOKIE_NAME) {
        if constant_time_eq(cookie_val.as_bytes(), expected_token.as_bytes()) {
            return (true, false);
        }
    }
    (false, false)
}

pub fn apply_security_headers(resp: &mut HttpResponse, csp_nonce: Option<&str>) {
    resp.set_header("Vary", "Sec-Fetch-Dest, Sec-Fetch-Mode, Sec-Fetch-Site");
    resp.set_header("X-Content-Type-Options", "nosniff");
    resp.set_header("X-Frame-Options", "DENY");
    resp.set_header("Referrer-Policy", "no-referrer");
    resp.set_header("Cross-Origin-Opener-Policy", "same-origin-allow-popups");
    resp.set_header("Cross-Origin-Resource-Policy", "same-origin");
    resp.set_header(
        "Permissions-Policy",
        "camera=(), geolocation=(), microphone=()",
    );

    if let Some(nonce) = csp_nonce {
        let csp = format!(
            "default-src 'self'; script-src 'nonce-{nonce}' 'strict-dynamic'; style-src 'self'; img-src 'self' data:; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'; require-trusted-types-for 'script'"
        );
        resp.set_header("Content-Security-Policy", csp);
    }
}
