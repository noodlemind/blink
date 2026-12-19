use std::io;

use super::http::{HttpRequest, HttpResponse};

pub const SESSION_COOKIE_NAME: &str = "blink_session";

pub fn generate_random_hex(byte_len: usize) -> io::Result<String> {
    let mut buf = vec![0u8; byte_len];
    fill_os_random(&mut buf)?;
    let mut out = String::with_capacity(byte_len * 2);
    for byte in buf {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    Ok(out)
}

#[cfg(unix)]
fn fill_os_random(buf: &mut [u8]) -> io::Result<()> {
    use std::fs::File;
    use std::io::Read;
    let mut file = File::open("/dev/urandom")?;
    file.read_exact(buf)
}

#[cfg(windows)]
fn fill_os_random(buf: &mut [u8]) -> io::Result<()> {
    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;
    #[link(name = "bcrypt")]
    extern "system" {
        fn BCryptGenRandom(
            h_algorithm: *mut std::ffi::c_void,
            pb_buffer: *mut u8,
            cb_buffer: u32,
            dw_flags: u32,
        ) -> i32;
    }

    let len = u32::try_from(buf.len()).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "random byte length exceeds u32::MAX",
        )
    })?;
    if len == 0 {
        return Ok(());
    }
    // SAFETY: `h_algorithm` is null because `BCRYPT_USE_SYSTEM_PREFERRED_RNG` is set,
    // and `buf` is a valid mutable buffer of `len` bytes for the duration of the call.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            buf.as_mut_ptr(),
            len,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "BCryptGenRandom failed with NTSTATUS 0x{:08x}",
            status as u32
        )))
    }
}

#[cfg(not(any(unix, windows)))]
fn fill_os_random(_buf: &mut [u8]) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "OS CSPRNG is unsupported on this platform",
    ))
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = std::hint::black_box(0u8);
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff = std::hint::black_box(diff | (std::hint::black_box(x) ^ std::hint::black_box(y)));
    }
    std::hint::black_box(diff) == 0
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

fn is_allowed_origin(origin: &str, port: u16) -> bool {
    let lower = origin.trim().to_ascii_lowercase();
    let expected_ip = format!("http://127.0.0.1:{port}");
    let expected_lh = format!("http://localhost:{port}");
    lower == expected_ip || lower == expected_lh
}

pub fn validate_origin_for_mutation(req: &HttpRequest, port: u16, via_bearer: bool) -> bool {
    if matches!(req.method.as_str(), "GET" | "HEAD") {
        return true;
    }
    if let Some(origin) = req.header("origin") {
        return is_allowed_origin(origin, port);
    }
    if via_bearer {
        return true;
    }
    req.header("sec-fetch-site")
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("same-origin"))
}

pub fn has_disallowed_origin(req: &HttpRequest, port: u16) -> bool {
    req.header("origin")
        .is_some_and(|origin| !is_allowed_origin(origin, port))
}

pub fn authenticate(req: &HttpRequest, bearer_token: &str, cookie_token: &str) -> (bool, bool) {
    if let Some(auth) = req.header("authorization") {
        if let Some(bearer) = auth
            .strip_prefix("Bearer ")
            .or_else(|| auth.strip_prefix("bearer "))
        {
            if constant_time_eq(bearer.trim().as_bytes(), bearer_token.as_bytes()) {
                return (true, true);
            }
        }
    }
    if let Some(cookie_val) = req.cookie(SESSION_COOKIE_NAME) {
        if constant_time_eq(cookie_val.as_bytes(), cookie_token.as_bytes()) {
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

    let csp = match csp_nonce {
        Some(nonce) => format!(
            "default-src 'self'; script-src 'nonce-{nonce}' 'strict-dynamic'; style-src 'self'; img-src 'self' data:; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'; require-trusted-types-for 'script'"
        ),
        None => "default-src 'none'; frame-ancestors 'none'".to_string(),
    };
    resp.set_header("Content-Security-Policy", csp);
}
