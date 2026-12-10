#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

fn run_blink_env(
    home: &Path,
    cache_dir: &Path,
    args: &[&str],
    stdin_data: Option<&str>,
    trace: bool,
) -> std::process::Output {
    let bin = env!("CARGO_BIN_EXE_blink");
    let mut cmd = Command::new(bin);
    cmd.env("BLINK_HOME", home)
        .env("BLINK_CACHE_DIR", cache_dir)
        .args(args)
        .stdin(if stdin_data.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if trace {
        cmd.env("BLINK_TRACE", "1");
    } else {
        cmd.env_remove("BLINK_TRACE");
    }

    let mut child = cmd.spawn().unwrap();
    if let Some(input) = stdin_data {
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(input.as_bytes()).unwrap();
    }
    child.wait_with_output().unwrap()
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn normalize_value(val: &mut Value, home_str: &str, cache_str: &str) {
    match val {
        Value::String(s) => {
            let norm = s.replace('\\', "/");
            let norm_home = home_str.replace('\\', "/");
            let norm_cache = cache_str.replace('\\', "/");
            if is_sha256_hex(&norm) {
                *s = "<REV>".to_string();
                return;
            }
            let replaced = norm
                .replace(&norm_home, "<HOME>")
                .replace(&norm_cache, "<CACHE>");
            // Normalize index_path suffix `<CACHE>/notebooks/.../index.sqlite`
            if replaced.starts_with("<CACHE>/notebooks/") && replaced.ends_with("/index.sqlite") {
                *s = "<CACHE>/notebooks/<NB_KEY>/index.sqlite".to_string();
            } else {
                *s = replaced;
            }
        }
        Value::Array(arr) => {
            for item in arr {
                normalize_value(item, home_str, cache_str);
            }
        }
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                if matches!(k.as_str(), "rev" | "prev_rev" | "new_rev" | "expect_rev")
                    && v.as_str().is_some_and(is_sha256_hex)
                {
                    *v = Value::String("<REV>".into());
                    continue;
                }
                if k == "docid"
                    && v.as_str()
                        .is_some_and(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                {
                    *v = Value::String("<DOCID>".into());
                    continue;
                }
                if k == "ts" && v.is_string() {
                    *v = Value::String("<TS>".into());
                    continue;
                }
                if k == "score" && v.is_number() {
                    *v = Value::from(0.0);
                    continue;
                }
                normalize_value(v, home_str, cache_str);
            }
        }
        _ => {}
    }
}

fn snapshot_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("snapshots")
        .join(format!("{name}.json"))
}

fn assert_json_snapshot(name: &str, actual: &Value) {
    let path = snapshot_path(name);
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
            "missing golden snapshot {} ({e}); run with UPDATE_SNAPSHOTS=1 to create",
            path.display()
        )
    });
    let expected: Value = serde_json::from_str(&expected_raw).unwrap();
    assert_eq!(
        actual,
        &expected,
        "golden contract mismatch for `{name}` ({})",
        path.display()
    );
}

#[test]
fn golden_cli_json_envelopes_exit_codes_doctor_verify_and_trace_isolation() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let cache = tmp.path().join("cache");
    let home_str = home.to_string_lossy().to_string();
    let cache_str = cache.to_string_lossy().to_string();

    // 1. doc put -> exit 0
    let put_a = run_blink_env(
        &home,
        &cache,
        &["--json", "doc", "put", "plans/p1.md"],
        Some("---\nid: plan/1\ntitle: Plan One\nkind: plan\nstatus: active\n---\n\nLinks [[Spec One]].\n"),
        false,
    );
    assert_eq!(put_a.status.code(), Some(0));
    let mut put_val: Value = serde_json::from_slice(&put_a.stdout).unwrap();
    let p1_rev = put_val["data"]["rev"].as_str().unwrap().to_string();
    normalize_value(&mut put_val, &home_str, &cache_str);
    assert_json_snapshot("cli_doc_put", &put_val);

    let put_b = run_blink_env(
        &home,
        &cache,
        &["--json", "doc", "put", "specs/s1.md"],
        Some("---\nid: spec/1\ntitle: Spec One\nkind: spec\nstatus: active\n---\n\nDetails.\n"),
        false,
    );
    assert_eq!(put_b.status.code(), Some(0));

    // 2. doc get -> exit 0 (also run with BLINK_TRACE=1 to verify stderr JSONL does not pollute stdout)
    let get_out = run_blink_env(
        &home,
        &cache,
        &["--json", "doc", "get", "plan/1", "--backlinks"],
        None,
        true,
    );
    assert_eq!(get_out.status.code(), Some(0));
    let mut get_val: Value = serde_json::from_slice(&get_out.stdout).unwrap();
    normalize_value(&mut get_val, &home_str, &cache_str);
    assert_json_snapshot("cli_doc_get", &get_val);

    // BLINK_TRACE=1 must emit parseable JSONL lines to stderr without touching stdout.
    let stderr_str = String::from_utf8_lossy(&get_out.stderr);
    for line in stderr_str.lines().filter(|l| !l.trim().is_empty()) {
        let trace_ev: Value = serde_json::from_str(line)
            .unwrap_or_else(|e| panic!("invalid trace JSONL line `{line}`: {e}"));
        assert!(trace_ev["ts"].is_string());
        assert!(trace_ev["event"].is_string());
        assert!(trace_ev["detail"].is_string());
    }

    // 3. doc search -> exit 0
    let search_out = run_blink_env(
        &home,
        &cache,
        &["--json", "doc", "search", "--where", "kind=plan", "Plan"],
        None,
        false,
    );
    assert_eq!(search_out.status.code(), Some(0));
    let mut search_val: Value = serde_json::from_slice(&search_out.stdout).unwrap();
    normalize_value(&mut search_val, &home_str, &cache_str);
    assert_json_snapshot("cli_doc_search", &search_val);

    // 4. doc graph & doc path -> exit 0
    let graph_out = run_blink_env(
        &home,
        &cache,
        &[
            "--json",
            "doc",
            "graph",
            "--orphans",
            "--dangling",
            "--cycles",
        ],
        None,
        false,
    );
    assert_eq!(graph_out.status.code(), Some(0));
    let mut graph_val: Value = serde_json::from_slice(&graph_out.stdout).unwrap();
    normalize_value(&mut graph_val, &home_str, &cache_str);
    assert_json_snapshot("cli_doc_graph", &graph_val);

    let path_out = run_blink_env(
        &home,
        &cache,
        &[
            "--json",
            "doc",
            "path",
            "plans/p1.md",
            "specs/s1.md",
            "--direction",
            "out",
        ],
        None,
        false,
    );
    assert_eq!(path_out.status.code(), Some(0));
    let mut path_val: Value = serde_json::from_slice(&path_out.stdout).unwrap();
    normalize_value(&mut path_val, &home_str, &cache_str);
    assert_json_snapshot("cli_doc_path", &path_val);

    // 5. doctor --verify --json -> exit 0 with ok=true
    let doc_ver_out = run_blink_env(
        &home,
        &cache,
        &["--json", "doctor", "--verify"],
        None,
        false,
    );
    assert_eq!(doc_ver_out.status.code(), Some(0));
    let mut doc_ver_val: Value = serde_json::from_slice(&doc_ver_out.stdout).unwrap();
    normalize_value(&mut doc_ver_val, &home_str, &cache_str);
    assert_eq!(doc_ver_val["verification"]["ok"], Value::Bool(true));
    #[cfg(feature = "sqlite-index")]
    assert_json_snapshot("cli_doctor_verify", &doc_ver_val);

    // 6. Error envelopes & exit codes: E_USAGE (2), E_NOT_FOUND (3), E_CONFLICT (4)
    let err_usage = run_blink_env(
        &home,
        &cache,
        &["--json", "--bogus-flag", "doc", "list"],
        None,
        false,
    );
    assert_eq!(err_usage.status.code(), Some(2));
    let mut usage_val: Value = serde_json::from_slice(&err_usage.stdout).unwrap();
    assert_eq!(usage_val["content_trust"], "untrusted");
    normalize_value(&mut usage_val, &home_str, &cache_str);
    assert_json_snapshot("cli_err_usage", &usage_val);

    let err_not_found = run_blink_env(
        &home,
        &cache,
        &["--json", "doc", "get", "missing/doc"],
        None,
        false,
    );
    assert_eq!(err_not_found.status.code(), Some(3));
    let mut not_found_val: Value = serde_json::from_slice(&err_not_found.stdout).unwrap();
    assert_eq!(not_found_val["content_trust"], "untrusted");
    normalize_value(&mut not_found_val, &home_str, &cache_str);
    assert_json_snapshot("cli_err_not_found", &not_found_val);

    let err_conflict = run_blink_env(
        &home,
        &cache,
        &[
            "--json",
            "doc",
            "amend",
            "plans/p1.md",
            "--expect-rev",
            &p1_rev.replacen(
                p1_rev.chars().next().unwrap(),
                if p1_rev.starts_with('0') { "1" } else { "0" },
                1,
            ),
            "--set",
            "status=retired",
        ],
        None,
        false,
    );
    assert_eq!(err_conflict.status.code(), Some(4));
    let mut conflict_val: Value = serde_json::from_slice(&err_conflict.stdout).unwrap();
    assert_eq!(conflict_val["content_trust"], "untrusted");
    normalize_value(&mut conflict_val, &home_str, &cache_str);
    assert_json_snapshot("cli_err_conflict", &conflict_val);
}
