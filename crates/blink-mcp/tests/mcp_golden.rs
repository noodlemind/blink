#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::Value;

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn normalize_mcp(val: &mut Value, home_str: &str, cache_str: &str) {
    match val {
        Value::String(s) => {
            let norm = s.replace('\\', "/");
            if is_sha256_hex(&norm) {
                *s = "<REV>".to_string();
                return;
            }
            // If embedded JSON string inside MCP content[0].text, normalize recursively too.
            if (norm.starts_with('{') || norm.starts_with('[')) && norm.ends_with(['}', ']']) {
                if let Ok(mut inner) = serde_json::from_str::<Value>(&norm) {
                    normalize_mcp(&mut inner, home_str, cache_str);
                    *s = serde_json::to_string(&inner).unwrap();
                    return;
                }
            }
            let norm_home = home_str.replace('\\', "/");
            let norm_cache = cache_str.replace('\\', "/");
            *s = norm
                .replace(&norm_home, "<HOME>")
                .replace(&norm_cache, "<CACHE>");
        }
        Value::Array(arr) => {
            for item in arr {
                normalize_mcp(item, home_str, cache_str);
            }
        }
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                if k == "docid"
                    && v.as_str()
                        .is_some_and(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                {
                    *v = Value::String("<DOCID>".into());
                    continue;
                }
                if matches!(k.as_str(), "rev" | "prev_rev" | "new_rev")
                    && v.as_str().is_some_and(is_sha256_hex)
                {
                    *v = Value::String("<REV>".into());
                    continue;
                }
                normalize_mcp(v, home_str, cache_str);
            }
        }
        _ => {}
    }
}

fn assert_mcp_snapshot(name: &str, actual: &Value) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("snapshots")
        .join(format!("{name}.json"));
    let rendered = format!("{}\n", serde_json::to_string_pretty(actual).unwrap());
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, &rendered).unwrap();
        return;
    }
    let expected_raw = fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "missing MCP snapshot {} ({e}); run with UPDATE_SNAPSHOTS=1 to create",
            path.display()
        )
    });
    let expected: Value = serde_json::from_str(&expected_raw).unwrap();
    assert_eq!(actual, &expected, "MCP snapshot mismatch for `{name}`");
}

#[test]
fn golden_mcp_initialize_tools_list_and_call_envelopes() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let cache = tmp.path().join("cache");
    let home_str = home.to_string_lossy().to_string();
    let cache_str = cache.to_string_lossy().to_string();
    let bin = env!("CARGO_BIN_EXE_blink-mcp");

    let mut child = Command::new(bin)
        .env("BLINK_HOME", &home)
        .env("BLINK_CACHE_DIR", &cache)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let requests = [
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": { "name": "golden-test", "version": "1.0" }
            }
        }),
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": {}
        }),
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "blink_doc_put",
                "arguments": {
                    "rel_path": "plans/g1.md",
                    "content": "---\nid: g/1\ntitle: Golden Plan\nkind: plan\nstatus: active\n---\n\nGolden body.\n",
                    "create_only": true
                }
            }
        }),
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "blink_doc_get",
                "arguments": { "target": "g/1" }
            }
        }),
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "blink_doc_get",
                "arguments": { "target": "nonexistent/doc" }
            }
        }),
    ];

    {
        let mut stdin = child.stdin.take().unwrap();
        for req in &requests {
            writeln!(stdin, "{req}").unwrap();
        }
    }

    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "blink-mcp exited {}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).unwrap();
    let mut responses: Vec<Value> = stdout
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(responses.len(), 5);

    for resp in &mut responses {
        normalize_mcp(resp, &home_str, &cache_str);
    }

    assert_mcp_snapshot("mcp_initialize", &responses[0]);
    assert_mcp_snapshot("mcp_tools_list", &responses[1]);
    assert_mcp_snapshot("mcp_doc_put", &responses[2]);
    assert_mcp_snapshot("mcp_doc_get_ok", &responses[3]);
    assert_mcp_snapshot("mcp_doc_get_err", &responses[4]);
}
