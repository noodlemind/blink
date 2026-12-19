use std::env;
use std::io::Write;

use chrono::{SecondsFormat, Utc};

/// Return `true` when structured stderr diagnostics are enabled via `BLINK_TRACE=1|true|yes`.
pub fn enabled() -> bool {
    let Some(raw) = env::var_os("BLINK_TRACE") else {
        return false;
    };
    let s = raw.to_string_lossy();
    matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes")
}

/// Emit a single JSONL diagnostic line to `stderr` when `BLINK_TRACE` is enabled.
pub fn emit(event: &str, duration_ms: Option<f64>, detail: &str) {
    if !enabled() {
        return;
    }
    let ts = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    let mut line = String::with_capacity(128 + event.len() + detail.len());
    line.push_str("{\"ts\":");
    push_json_escaped(&mut line, &ts);
    line.push_str(",\"event\":");
    push_json_escaped(&mut line, event);
    if let Some(ms) = duration_ms {
        if ms.is_finite() {
            line.push_str(&format!(",\"ms\":{ms:.3}"));
        }
    }
    line.push_str(",\"detail\":");
    push_json_escaped(&mut line, detail);
    line.push_str("}\n");

    let mut stderr = std::io::stderr().lock();
    let _ = stderr.write_all(line.as_bytes());
}

pub(crate) fn push_json_escaped(out: &mut String, raw: &str) {
    use std::fmt::Write as _;
    out.push('"');
    for ch in raw.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_string_escaping_handles_control_chars_and_quotes() {
        let mut buf = String::new();
        push_json_escaped(&mut buf, "a\"b\\c\nd\x07");
        assert_eq!(buf, "\"a\\\"b\\\\c\\nd\\u0007\"");
    }
}
