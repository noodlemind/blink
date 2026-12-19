#![cfg(feature = "web")]
#![allow(clippy::unwrap_used)]

use std::io::Cursor;

use blink::engine::Blink;
use blink::web::api::{handle_request, WebState};
use blink::web::http::process_http_exchange;
use blink::web::{start_server, WebConfig};
use serde_json::{json, Value};
use tempfile::TempDir;

struct RawHttpResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl RawHttpResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn json(&self) -> Value {
        serde_json::from_str(&self.body).expect("valid JSON response")
    }
}

fn send_raw(
    state: &WebState,
    method: &str,
    target: &str,
    extra_headers: &[(&str, &str)],
    body: Option<&str>,
) -> RawHttpResponse {
    let body_bytes = body.unwrap_or("").as_bytes();
    let has_host = extra_headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("host"));

    let mut req = format!("{method} {target} HTTP/1.1\r\n");
    if !has_host {
        req.push_str(&format!("Host: 127.0.0.1:{}\r\n", state.port));
    }
    for (k, v) in extra_headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
        req.push_str(&format!("Content-Length: {}\r\n", body_bytes.len()));
    }
    req.push_str("Connection: close\r\n\r\n");

    let mut wire_in = req.into_bytes();
    wire_in.extend_from_slice(body_bytes);

    let mut raw = Vec::new();
    process_http_exchange(Cursor::new(wire_in), &mut raw, &|parsed| {
        handle_request(state, parsed)
    });

    let text = String::from_utf8_lossy(&raw).to_string();
    let (head, body_part) = text.split_once("\r\n\r\n").expect("HTTP header separator");
    let mut lines = head.lines();
    let status_line = lines.next().expect("status line");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .expect("status code")
        .parse::<u16>()
        .expect("numeric status");

    let mut headers = Vec::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }

    RawHttpResponse {
        status,
        headers,
        body: body_part.to_string(),
    }
}

fn build_test_state() -> (TempDir, WebState) {
    let tmp = TempDir::new().unwrap();
    let state = WebState::new(
        tmp.path().to_path_buf(),
        "active".to_string(),
        None,
        "test-session-token-0123456789abcdef".to_string(),
        "test-bootstrap-token-fedcba9876543210".to_string(),
        "test-cookie-token-aabbccddeeff001122".to_string(),
        4173,
    );
    (tmp, state)
}

#[test]
fn web_server_binds_loopback_and_stops_cleanly() {
    let tmp = TempDir::new().unwrap();
    let server = start_server(WebConfig {
        home: tmp.path().to_path_buf(),
        notebook: None,
        port: Some(0),
        open_browser: false,
    })
    .unwrap();
    assert!(server.addr.ip().is_loopback());
    assert!(server.addr.port() > 0);
    assert!(server.url().starts_with(&server.base_url()));
    assert!(server
        .url()
        .contains(&format!("?token={}", server.bootstrap_token)));
    assert_ne!(server.token, server.bootstrap_token);
    server.stop();
}

#[test]
fn web_security_headers_auth_and_csrf_guards() {
    let (_tmp, state) = build_test_state();
    let origin = format!("http://127.0.0.1:{}", state.port);
    let bootstrap_tok = state
        .bootstrap_token
        .lock()
        .unwrap()
        .clone()
        .expect("bootstrap token present");

    // 1. Bad Host header is rejected with 403.
    let bad_host = send_raw(&state, "GET", "/", &[("Host", "evil.example:4173")], None);
    assert_eq!(bad_host.status, 403);
    assert_eq!(
        bad_host.header("Content-Security-Policy"),
        Some("default-src 'none'; frame-ancestors 'none'")
    );

    // 2. Cross-site Fetch Metadata on /api/* is rejected with 403 BEFORE auth.
    let cross_site = send_raw(
        &state,
        "GET",
        "/api/meta",
        &[("Sec-Fetch-Site", "cross-site")],
        None,
    );
    assert_eq!(cross_site.status, 403);

    // 3. Foreign Origin on GET /api/* is rejected with 403.
    let bad_get_origin = send_raw(
        &state,
        "GET",
        "/api/meta",
        &[
            ("Authorization", &format!("Bearer {}", state.token)),
            ("Origin", "https://evil.example"),
        ],
        None,
    );
    assert_eq!(bad_get_origin.status, 403);

    // 4. Unauthenticated /api/meta returns 401.
    let unauth = send_raw(&state, "GET", "/api/meta", &[], None);
    assert_eq!(unauth.status, 401);

    // 5. Long-lived token is NOT accepted via GET /?token=... URL query.
    let url_long_tok = send_raw(
        &state,
        "GET",
        &format!("/?token={}", state.token),
        &[],
        None,
    );
    assert_eq!(url_long_tok.status, 200);
    assert!(url_long_tok.header("Set-Cookie").is_none());

    // 6. HEAD /?token=<bootstrap_token> does not consume bootstrap token or set cookie.
    let head_tok = send_raw(
        &state,
        "HEAD",
        &format!("/?token={bootstrap_tok}"),
        &[],
        None,
    );
    assert_eq!(head_tok.status, 200);
    assert!(head_tok.header("set-cookie").is_none());
    assert!(head_tok.body.is_empty());

    // 7. One-time bootstrap token via GET /?token=... sets cookie_token and redirects.
    let exchange = send_raw(
        &state,
        "GET",
        &format!("/?token={bootstrap_tok}"),
        &[],
        None,
    );
    assert_eq!(exchange.status, 302);
    let set_cookie = exchange.header("Set-Cookie").expect("Set-Cookie header");
    assert!(set_cookie.contains(&format!("blink_session={}", state.cookie_token)));
    assert!(!set_cookie.contains(&state.token));
    assert!(set_cookie.contains("HttpOnly"));
    assert!(set_cookie.contains("SameSite=Strict"));
    assert!(!set_cookie.contains("Secure"));

    // Replaying the bootstrap token a second time must NOT issue a cookie.
    let replay = send_raw(
        &state,
        "GET",
        &format!("/?token={bootstrap_tok}"),
        &[],
        None,
    );
    assert_eq!(replay.status, 200);
    assert!(replay.header("Set-Cookie").is_none());

    // 8. POST /api/auth exchanges long-lived token for cookie_token; bad token/origin rejected.
    let bad_auth_origin = send_raw(
        &state,
        "POST",
        "/api/auth",
        &[("Origin", "https://evil.example")],
        Some(&json!({ "token": state.token }).to_string()),
    );
    assert_eq!(bad_auth_origin.status, 403);

    let bad_auth_tok = send_raw(
        &state,
        "POST",
        "/api/auth",
        &[("Origin", &origin)],
        Some(r#"{"token":"wrong-token"}"#),
    );
    assert_eq!(bad_auth_tok.status, 401);

    let good_auth = send_raw(
        &state,
        "POST",
        "/api/auth",
        &[("Origin", &origin)],
        Some(&json!({ "token": state.token }).to_string()),
    );
    assert_eq!(good_auth.status, 200);
    let auth_cookie = good_auth
        .header("Set-Cookie")
        .expect("Set-Cookie on /api/auth");
    assert!(auth_cookie.contains(&format!("blink_session={}", state.cookie_token)));

    // 9. Bearer token and cookie token are strictly separated.
    let bearer_with_cookie_tok = send_raw(
        &state,
        "GET",
        "/api/meta",
        &[("Authorization", &format!("Bearer {}", state.cookie_token))],
        None,
    );
    assert_eq!(bearer_with_cookie_tok.status, 401);

    let cookie_with_bearer_tok = send_raw(
        &state,
        "GET",
        "/api/meta",
        &[("Cookie", &format!("blink_session={}", state.token))],
        None,
    );
    assert_eq!(cookie_with_bearer_tok.status, 401);

    // 10. GET / carries strict CSP nonce; non-/ responses carry default-src 'none'.
    let index = send_raw(&state, "GET", "/", &[], None);
    assert_eq!(index.status, 200);
    let csp = index.header("Content-Security-Policy").expect("CSP header");
    assert!(csp.contains("script-src 'nonce-"));
    assert!(csp.contains("require-trusted-types-for 'script'"));
    assert_eq!(index.header("X-Frame-Options"), Some("DENY"));
    assert_eq!(index.header("X-Content-Type-Options"), Some("nosniff"));
    assert!(!index.body.contains("__BLINK_CSP_NONCE__"));

    let css = send_raw(&state, "GET", "/app.css", &[], None);
    assert_eq!(css.status, 200);
    assert_eq!(
        css.header("Content-Security-Policy"),
        Some("default-src 'none'; frame-ancestors 'none'")
    );

    let fav = send_raw(&state, "GET", "/favicon.ico", &[], None);
    assert_eq!(fav.status, 204);
    assert!(fav.header("Content-Length").is_none());

    // 11. Cross-origin POST with valid cookie is rejected with 403.
    let cookie_header = format!("blink_session={}", state.cookie_token);
    let cross_origin_post = send_raw(
        &state,
        "POST",
        "/api/capture",
        &[
            ("Cookie", &cookie_header),
            ("Origin", "https://attacker.example"),
        ],
        Some(r#"{"text":"pwned"}"#),
    );
    assert_eq!(cross_origin_post.status, 403);

    // 12. Arbitrary filesystem path notebook switching is rejected with 400.
    let auth_header = format!("Bearer {}", state.token);
    let path_injection = send_raw(
        &state,
        "POST",
        "/api/notebook",
        &[("Authorization", &auth_header)],
        Some(r#"{"name":"/tmp/evil-notebook","create":true}"#),
    );
    assert_eq!(path_injection.status, 400);

    // 13. Duplicate single-value security/framing headers return 400, and oversized header line returns 431.
    let host_val = format!("127.0.0.1:{}", state.port);
    let dup_host = send_raw(
        &state,
        "GET",
        "/api/state",
        &[
            ("Host", &host_val),
            ("Host", &host_val),
            ("Authorization", &auth_header),
        ],
        None,
    );
    assert_eq!(dup_host.status, 400);

    let dup_cl = send_raw(
        &state,
        "POST",
        "/api/capture",
        &[
            ("Authorization", &auth_header),
            ("Content-Length", "15"),
            ("Content-Length", "15"),
        ],
        Some(r#"{"text":"dup"}"#),
    );
    assert_eq!(dup_cl.status, 400);

    let huge_val = "x".repeat(20 * 1024);
    let raw_huge = format!(
        "GET / HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Huge: {huge_val}",
        state.port
    );
    let mut huge_out = Vec::new();
    process_http_exchange(raw_huge.as_bytes(), &mut huge_out, &|req| {
        handle_request(&state, req)
    });
    let huge_resp = String::from_utf8_lossy(&huge_out);
    assert!(
        huge_resp.starts_with("HTTP/1.1 431 "),
        "expected 431 for oversized header without newline, got: {}",
        huge_resp.lines().next().unwrap_or("")
    );

    // 14. Unauthenticated POST with disallowed Origin fails with 403 before auth (401).
    let unauth_bad_origin = send_raw(
        &state,
        "POST",
        "/api/capture",
        &[("Origin", "https://evil.example")],
        Some(r#"{"text":"unauth"}"#),
    );
    assert_eq!(unauth_bad_origin.status, 403);

    // 15. HEAD / returns 200 with Content-Length > 0 and empty body.
    let head_root = send_raw(&state, "HEAD", "/", &[], None);
    assert_eq!(head_root.status, 200);
    assert!(head_root.body.is_empty());
    let cl: usize = head_root
        .header("content-length")
        .expect("Content-Length on HEAD")
        .parse()
        .expect("numeric Content-Length");
    assert!(cl > 0);
}

#[test]
fn web_workflows_capture_tasks_search_nodes_cas_and_sync() {
    let (tmp, state) = build_test_state();
    let auth = format!("Bearer {}", state.token);
    let origin = format!("http://127.0.0.1:{}", state.port);

    // Initial state fingerprint
    let state1 = send_raw(
        &state,
        "GET",
        "/api/state",
        &[("Authorization", &auth)],
        None,
    );
    assert_eq!(state1.status, 200);
    let fp1 = state1.json()["data"]["fingerprint"]
        .as_str()
        .unwrap()
        .to_string();

    // Date preview
    let preview = send_raw(
        &state,
        "POST",
        "/api/date-preview",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(r#"{"text":"ship release tomorrow #p1"}"#),
    );
    assert_eq!(preview.status, 200);
    assert!(preview.json()["data"]["date"]["iso"].is_string());

    // Capture a note mentioning an unlinked page title and a task
    let cap_note = send_raw(
        &state,
        "POST",
        "/api/capture",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(r#"{"text":"Review Alpha Protocol architecture with [[Team]]"}"#),
    );
    assert_eq!(cap_note.status, 200);

    let cap_task = send_raw(
        &state,
        "POST",
        "/api/capture",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(r#"{"text":"Buy oat milk #p2","kind":"task"}"#),
    );
    assert_eq!(cap_task.status, 200);

    // Day view shows entries and tasks
    let day = send_raw(&state, "GET", "/api/day", &[("Authorization", &auth)], None);
    assert_eq!(day.status, 200);
    let day_json = day.json();
    assert!(!day_json["data"]["entries"].as_array().unwrap().is_empty());
    assert_eq!(day_json["data"]["tasks"].as_array().unwrap().len(), 1);

    // Task toggle & priority
    let tasks = send_raw(
        &state,
        "GET",
        "/api/tasks",
        &[("Authorization", &auth)],
        None,
    );
    assert_eq!(tasks.status, 200);
    let ref_id = tasks.json()["data"]["tasks"][0]["ref_id"]
        .as_str()
        .unwrap()
        .to_string();

    let prio = send_raw(
        &state,
        "POST",
        "/api/tasks/priority",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(&json!({ "ref_id": ref_id, "priority": 1 }).to_string()),
    );
    assert_eq!(prio.status, 200);
    assert!(prio.json()["data"]["new_line"]
        .as_str()
        .unwrap()
        .contains("#p1"));

    let toggle = send_raw(
        &state,
        "POST",
        "/api/tasks/toggle",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(&json!({ "ref_id": ref_id }).to_string()),
    );
    assert_eq!(toggle.status, 200);
    assert_eq!(toggle.json()["data"]["done"], true);

    // Search finds captured note
    let search = send_raw(
        &state,
        "GET",
        "/api/search?q=architecture",
        &[("Authorization", &auth)],
        None,
    );
    assert_eq!(search.status, 200);
    assert!(!search.json()["data"]["results"]
        .as_array()
        .unwrap()
        .is_empty());

    // Create note, list nodes, open node (sees unlinked mention), and link it
    let created = send_raw(
        &state,
        "POST",
        "/api/notes",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(r#"{"title":"Alpha Protocol","body":"Initial protocol notes."}"#),
    );
    assert_eq!(created.status, 200);
    let note_rel = created.json()["data"]["rel_path"]
        .as_str()
        .unwrap()
        .to_string();

    let nodes = send_raw(
        &state,
        "GET",
        "/api/nodes",
        &[("Authorization", &auth)],
        None,
    );
    assert_eq!(nodes.status, 200);
    assert!(nodes.json()["data"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["title"] == "Alpha Protocol"));

    let node_view = send_raw(
        &state,
        "GET",
        "/api/node?target=Alpha%20Protocol",
        &[("Authorization", &auth)],
        None,
    );
    assert_eq!(node_view.status, 200);
    let unlinked = node_view.json()["data"]["unlinked"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(unlinked.len(), 1);

    let link_res = send_raw(
        &state,
        "POST",
        "/api/node/link-unlinked",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(
            &json!({
                "rel_path": unlinked[0]["rel_path"],
                "line": unlinked[0]["line"],
                "term": unlinked[0]["matched_term"],
                "target": "Alpha Protocol",
            })
            .to_string(),
        ),
    );
    assert_eq!(link_res.status, 200);

    let node_view_after = send_raw(
        &state,
        "GET",
        "/api/node?target=Alpha%20Protocol",
        &[("Authorization", &auth)],
        None,
    );
    assert_eq!(
        node_view_after.json()["data"]["linked"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // CAS doc get/put + 409 conflict guard
    let doc_get = send_raw(
        &state,
        "GET",
        &format!("/api/doc?target={note_rel}"),
        &[("Authorization", &auth)],
        None,
    );
    assert_eq!(doc_get.status, 200);
    let rev1 = doc_get.json()["data"]["rev"].as_str().unwrap().to_string();

    let doc_put = send_raw(
        &state,
        "PUT",
        "/api/doc",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(
            &json!({
                "rel_path": note_rel,
                "content": "# Alpha Protocol\n\nUpdated body.\n",
                "expect_rev": rev1,
            })
            .to_string(),
        ),
    );
    assert_eq!(doc_put.status, 200);
    let rev2 = doc_put.json()["data"]["rev"].as_str().unwrap().to_string();
    assert_ne!(rev1, rev2);

    // Stale CAS write must fail with 409 and preserve disk contents
    let stale_put = send_raw(
        &state,
        "PUT",
        "/api/doc",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(
            &json!({
                "rel_path": note_rel,
                "content": "# Alpha Protocol\n\nStale overwrite!\n",
                "expect_rev": rev1,
            })
            .to_string(),
        ),
    );
    assert_eq!(stale_put.status, 409);
    let stale_json = stale_put.json();
    assert_eq!(stale_json["error"]["code"], "E_CONFLICT");
    assert_eq!(stale_json["data"]["latest_rev"], rev2);
    assert!(stale_json["data"]["latest_content"]
        .as_str()
        .unwrap()
        .contains("Updated body."));

    // External CLI capture updates /api/state fingerprint
    let cli_engine = Blink::with_home(tmp.path().to_path_buf());
    cli_engine.capture("Captured from terminal").unwrap();
    let state2 = send_raw(
        &state,
        "GET",
        "/api/state",
        &[("Authorization", &auth)],
        None,
    );
    let fp2 = state2.json()["data"]["fingerprint"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(fp1, fp2);

    // Notebook creation, missing probe 404, and switching
    let missing_nb = send_raw(
        &state,
        "POST",
        "/api/notebook",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(r#"{"name":"does-not-exist","create":false}"#),
    );
    assert_eq!(missing_nb.status, 404);

    // Task referencing [[Alpha Protocol]] and child task backlink must not leak internal ^<hex> refs in /api/doc
    let ref_task = send_raw(
        &state,
        "POST",
        "/api/capture",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(r#"{"text":"[ ] Parent [[Alpha Protocol]] work"}"#),
    );
    assert_eq!(ref_task.status, 200);
    let ref_note = ref_task.json();
    let child_task = send_raw(
        &state,
        "POST",
        "/api/capture",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(
            &json!({
                "text": "[ ] Child [[Alpha Protocol]] subtask",
                "parent_rel_path": ref_note["data"]["note"]["rel_path"],
                "parent_line": ref_note["data"]["note"]["line_start"],
            })
            .to_string(),
        ),
    );
    assert_eq!(child_task.status, 200);

    let doc_with_backlinks = send_raw(
        &state,
        "GET",
        &format!("/api/doc?target={note_rel}"),
        &[("Authorization", &auth)],
        None,
    );
    assert_eq!(doc_with_backlinks.status, 200);
    let backlinks = doc_with_backlinks.json()["data"]["backlinks"]
        .as_array()
        .unwrap()
        .clone();
    assert!(!backlinks.is_empty());
    let mut saw_child = false;
    for bl in &backlinks {
        assert!(!bl["line_text"].as_str().unwrap().contains(" ^"));
        if let Some(parent) = bl["parent_text"].as_str() {
            assert!(!parent.contains(" ^"));
        }
        let children = bl["child_lines"].as_array().unwrap();
        if !children.is_empty() {
            saw_child = true;
        }
        for child in children {
            assert!(!child.as_str().unwrap().contains(" ^"));
        }
    }
    assert!(
        saw_child,
        "child_lines must be populated and stripped of refs"
    );

    let switch_nb = send_raw(
        &state,
        "POST",
        "/api/notebook",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(r#"{"name":"work","create":true}"#),
    );
    assert_eq!(switch_nb.status, 200);
    assert_eq!(switch_nb.json()["data"]["active_notebook"], "work");
}

#[test]
fn web_day_cleanup_literal_dates_nesting_inline_edit_and_parse_date() {
    let (_tmp, state) = build_test_state();
    let auth = format!("Bearer {}", state.token);
    let origin = format!("http://127.0.0.1:{}", state.port);

    // 1. Parse date endpoint resolves tomorrow
    let parsed = send_raw(
        &state,
        "POST",
        "/api/parse-date",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(r#"{"expr":"tomorrow"}"#),
    );
    assert_eq!(parsed.status, 200);
    let tomorrow_iso = parsed.json()["data"]["date"]
        .as_str()
        .expect("tomorrow date")
        .to_string();

    // 2. Capture a task scheduled tomorrow from today; verify tomorrow's day view:
    //    - empty rollover on future date
    //    - task appears in `tasks`
    //    - task is NOT duplicated in `scheduled`, and no `^hex` ref leaks
    let task_cap = send_raw(
        &state,
        "POST",
        "/api/capture",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(r#"{"text":"Ship clean release tomorrow #p1","kind":"task"}"#),
    );
    assert_eq!(task_cap.status, 200);
    assert!(task_cap.json()["data"]["undo"]["rel_path"].is_string());

    let tomorrow_day = send_raw(
        &state,
        "GET",
        &format!("/api/day?date={tomorrow_iso}"),
        &[("Authorization", &auth)],
        None,
    );
    assert_eq!(tomorrow_day.status, 200);
    let td = tomorrow_day.json();
    assert_eq!(td["data"]["rollover"].as_array().unwrap().len(), 0);
    assert_eq!(td["data"]["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(td["data"]["scheduled"].as_array().unwrap().len(), 0);

    // 3. Literal dates bypass expansion (`Esc` dismiss)
    let lit = send_raw(
        &state,
        "POST",
        "/api/capture",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(r#"{"text":"Keep tomorrow literal in [[Topic]]","literal_dates":true}"#),
    );
    assert_eq!(lit.status, 200);
    let lit_note = lit.json();
    let parent_rel = lit_note["data"]["note"]["rel_path"]
        .as_str()
        .unwrap()
        .to_string();
    let parent_line = lit_note["data"]["note"]["line_start"].as_u64().unwrap() as u32;
    assert!(lit_note["data"]["note"]["note_text"]
        .as_str()
        .unwrap()
        .contains("tomorrow"));

    // 4. Nested capture under parent bullet (`Tab` nesting)
    let nested = send_raw(
        &state,
        "POST",
        "/api/capture",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(
            &json!({
                "text": "Nested child insight",
                "parent_rel_path": parent_rel,
                "parent_line": parent_line,
            })
            .to_string(),
        ),
    );
    assert_eq!(nested.status, 200);

    // 5. Inline edit of a line
    let today_day = send_raw(&state, "GET", "/api/day", &[("Authorization", &auth)], None);
    let raw_content = today_day.json()["data"]["file"]["raw_content"]
        .as_str()
        .unwrap()
        .to_string();
    let raw_line = raw_content
        .lines()
        .nth((parent_line - 1) as usize)
        .unwrap()
        .to_string();
    assert!(!raw_line.contains(&format!("[[{tomorrow_iso}]]")));

    let edited_line = raw_line.replace("Keep tomorrow literal", "Edited inline cleanly");
    let edit_resp = send_raw(
        &state,
        "POST",
        "/api/entry/edit",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(
            &json!({
                "rel_path": parent_rel,
                "line": parent_line,
                "expected": raw_line,
                "replacement": edited_line,
            })
            .to_string(),
        ),
    );
    assert_eq!(edit_resp.status, 200);

    // 6. Search and node backlinks never leak internal `^16-hex` task refs
    let search_task = send_raw(
        &state,
        "GET",
        "/api/search?q=release",
        &[("Authorization", &auth)],
        None,
    );
    assert_eq!(search_task.status, 200);
    let search_body = search_task.body;
    assert!(!search_body.contains(" ^"));

    let topic_view = send_raw(
        &state,
        "GET",
        "/api/node?target=Topic",
        &[("Authorization", &auth)],
        None,
    );
    assert_eq!(topic_view.status, 200);
    assert!(topic_view.body.contains("Edited inline cleanly"));
    assert!(topic_view.body.contains("Nested child insight"));

    // 7. CLI composer parity: trailing /todo, // escape, ++ force capture, and UTF-16 date-preview spans
    let trailing_todo = send_raw(
        &state,
        "POST",
        "/api/capture",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(r#"{"text":"Buy espresso /todo"}"#),
    );
    assert_eq!(trailing_todo.status, 200);
    assert!(trailing_todo.json()["data"]["note"]["note_text"]
        .as_str()
        .unwrap()
        .contains("- [ ] Buy espresso"));

    let escaped_slash = send_raw(
        &state,
        "POST",
        "/api/capture",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(r#"{"text":"//not-a-command"}"#),
    );
    assert_eq!(escaped_slash.status, 200);
    assert!(escaped_slash.json()["data"]["note"]["note_text"]
        .as_str()
        .unwrap()
        .contains("/not-a-command"));

    let force_cap = send_raw(
        &state,
        "POST",
        "/api/capture",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(r#"{"text":"++ Force capture note"}"#),
    );
    assert_eq!(force_cap.status, 200);
    let force_text = force_cap.json()["data"]["note"]["note_text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(force_text.contains("Force capture note"));
    assert!(!force_text.contains("++"));

    let preview = send_raw(
        &state,
        "POST",
        "/api/date-preview",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(r#"{"text":"Ship ☕ tomorrow /todo"}"#),
    );
    assert_eq!(preview.status, 200);
    let pdata = preview.json();
    let expected_start = "Ship ☕ ".encode_utf16().count() as u64;
    let expected_end = "Ship ☕ tomorrow".encode_utf16().count() as u64;
    assert_eq!(
        pdata["data"]["date"]["start_utf16"].as_u64(),
        Some(expected_start)
    );
    assert_eq!(
        pdata["data"]["date"]["end_utf16"].as_u64(),
        Some(expected_end)
    );
}

#[test]
fn web_http_hardening_new_file_save_partial_nesting_and_cross_tab_isolation() {
    let (tmp, state) = build_test_state();
    let auth = format!("Bearer {}", state.token);
    let origin = format!("http://127.0.0.1:{}", state.port);

    // 1. New daily file save via PUT /api/doc with create_only: true succeeds once and 409s on overwrite.
    let create_new = send_raw(
        &state,
        "PUT",
        "/api/doc",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(
            &json!({
                "rel_path": "2026-03-01.md",
                "content": "- 09:00 Fresh daily note\n",
                "create_only": true,
            })
            .to_string(),
        ),
    );
    assert_eq!(create_new.status, 200);
    assert!(create_new.json()["data"]["rev"].is_string());

    let dup_create = send_raw(
        &state,
        "PUT",
        "/api/doc",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(
            &json!({
                "rel_path": "2026-03-01.md",
                "content": "- 09:01 Clobber attempt\n",
                "create_only": true,
            })
            .to_string(),
        ),
    );
    assert_eq!(dup_create.status, 409);

    // 2. Partial nesting payload is rejected with 400 E_INVALID_INPUT.
    for bad_nest in [
        json!({ "text": "orphan child", "parent_rel_path": "2026-03-01.md" }),
        json!({ "text": "orphan child", "parent_line": 1 }),
        json!({ "text": "zero line", "parent_rel_path": "2026-03-01.md", "parent_line": 0 }),
    ] {
        let res = send_raw(
            &state,
            "POST",
            "/api/capture",
            &[("Authorization", &auth), ("Origin", &origin)],
            Some(&bad_nest.to_string()),
        );
        assert_eq!(res.status, 400);
        assert_eq!(res.json()["error"]["code"], "E_INVALID_INPUT");
    }

    // 3. Cross-tab notebook isolation via X-Blink-Notebook header.
    let switch_work = send_raw(
        &state,
        "POST",
        "/api/notebook",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(r#"{"name":"work","create":true}"#),
    );
    assert_eq!(switch_work.status, 200);

    let cap_active = send_raw(
        &state,
        "POST",
        "/api/capture",
        &[
            ("Authorization", &auth),
            ("Origin", &origin),
            ("X-Blink-Notebook", "active"),
        ],
        Some(r#"{"text":"Tab A isolated note"}"#),
    );
    assert_eq!(cap_active.status, 200);

    let work_search = send_raw(
        &state,
        "GET",
        "/api/search?q=isolated",
        &[("Authorization", &auth)],
        None,
    );
    assert_eq!(work_search.status, 200);
    assert!(work_search.json()["data"]["results"]
        .as_array()
        .unwrap()
        .is_empty());

    let active_search = send_raw(
        &state,
        "GET",
        "/api/search?q=isolated",
        &[("Authorization", &auth), ("X-Blink-Notebook", "active")],
        None,
    );
    assert_eq!(active_search.status, 200);
    assert_eq!(
        active_search.json()["data"]["results"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // 4. Same-length edit to today's file updates /api/state fingerprint.
    let engine = Blink::with_home(tmp.path().to_path_buf());
    engine.capture("[ ] Toggle parity task").unwrap();
    let fp_before = send_raw(
        &state,
        "GET",
        "/api/state",
        &[("Authorization", &auth), ("X-Blink-Notebook", "active")],
        None,
    )
    .json()["data"]["fingerprint"]
        .as_str()
        .unwrap()
        .to_string();

    let today_path = engine
        .substrate()
        .paths()
        .daily_file_for(chrono::Local::now().date_naive());
    let before_txt = std::fs::read_to_string(&today_path).unwrap();
    let after_txt = before_txt.replacen("[ ]", "[x]", 1);
    assert_eq!(before_txt.len(), after_txt.len());
    blink_core::fs_safe::write_file_atomic_contained(
        &engine.substrate().paths().notebook_dir,
        &today_path,
        after_txt.as_bytes(),
        false,
    )
    .unwrap();

    let fp_after = send_raw(
        &state,
        "GET",
        "/api/state",
        &[("Authorization", &auth), ("X-Blink-Notebook", "active")],
        None,
    )
    .json()["data"]["fingerprint"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(fp_before, fp_after);

    // 5. HTTP parser hardening checks.
    let run_wire = |wire: &[u8]| -> String {
        let mut out = Vec::new();
        process_http_exchange(wire, &mut out, &|req| handle_request(&state, req));
        String::from_utf8_lossy(&out).to_string()
    };

    // Invalid UTF-8 in headers -> 400 (never silent 0-byte close)
    let mut bad_utf8 = b"GET / HTTP/1.1\r\nHost: 127.0.0.1:4173\r\nX-Bad: ".to_vec();
    bad_utf8.extend_from_slice(&[0xff, 0xfe]);
    bad_utf8.extend_from_slice(b"\r\n\r\n");
    assert!(run_wire(&bad_utf8).starts_with("HTTP/1.1 400 "));

    // Oversized non-UTF-8 header -> 431
    let mut huge_bad_utf8 = b"GET / HTTP/1.1\r\nHost: 127.0.0.1:4173\r\nX-Huge: ".to_vec();
    huge_bad_utf8.extend(std::iter::repeat_n(0xff, 20 * 1024));
    assert!(run_wire(&huge_bad_utf8).starts_with("HTTP/1.1 431 "));

    // Transfer-Encoding rejected (single and duplicate)
    let te_req =
        b"POST /api/capture HTTP/1.1\r\nHost: 127.0.0.1:4173\r\nTransfer-Encoding: chunked\r\n\r\n";
    assert!(run_wire(te_req).starts_with("HTTP/1.1 400 "));

    // Whitespace before `:` in header name rejected
    let ws_hdr = b"GET / HTTP/1.1\r\nHost : 127.0.0.1:4173\r\n\r\n";
    assert!(run_wire(ws_hdr).starts_with("HTTP/1.1 400 "));

    // Unsupported HTTP version rejected
    let bad_ver = b"GET / HTTP/1.9\r\nHost: 127.0.0.1:4173\r\n\r\n";
    assert!(run_wire(bad_ver).starts_with("HTTP/1.1 400 "));

    // Content-Length with leading `+` rejected
    let plus_cl =
        b"POST /api/capture HTTP/1.1\r\nHost: 127.0.0.1:4173\r\nContent-Length: +2\r\n\r\n{}";
    assert!(run_wire(plus_cl).starts_with("HTTP/1.1 400 "));

    // Malformed query percent-encoding returns 400
    let bad_query = b"GET /?q=%ZZ HTTP/1.1\r\nHost: 127.0.0.1:4173\r\n\r\n";
    assert!(run_wire(bad_query).starts_with("HTTP/1.1 400 "));

    // 6. Unicode notebook name via percent-encoded X-Blink-Notebook header + FIFO-safe /api/state
    let create_uni = send_raw(
        &state,
        "POST",
        "/api/notebook",
        &[("Authorization", &auth), ("Origin", &origin)],
        Some(r#"{"name":"日本語","create":true}"#),
    );
    assert_eq!(create_uni.status, 200);
    let uni_meta = send_raw(
        &state,
        "GET",
        "/api/meta",
        &[
            ("Authorization", &auth),
            ("X-Blink-Notebook", "%E6%97%A5%E6%9C%AC%E8%AA%9E"),
        ],
        None,
    );
    assert_eq!(uni_meta.status, 200);
    assert_eq!(uni_meta.json()["data"]["active_notebook"], "日本語");

    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let uni_dir = tmp.path().join("notebooks").join("日本語");
        let today_fifo = uni_dir.join(format!("{}.md", chrono::Local::now().format("%Y-%m-%d")));
        let c_path = CString::new(today_fifo.as_os_str().as_bytes()).unwrap();
        let rc = unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) };
        assert_eq!(rc, 0);
        let state_res = send_raw(
            &state,
            "GET",
            "/api/state",
            &[
                ("Authorization", &auth),
                ("X-Blink-Notebook", "%E6%97%A5%E6%9C%AC%E8%AA%9E"),
            ],
            None,
        );
        assert_eq!(state_res.status, 200);
    }
}

#[ignore]
#[test]
fn web_latency_benchmark() {
    use std::time::Instant;

    let (tmp, state) = build_test_state();
    let auth = format!("Bearer {}", state.token);
    let origin = format!("http://127.0.0.1:{}", state.port);

    // Seed 200 notes/entries + tasks to match CLI bench scale
    let engine = Blink::with_home(tmp.path().to_path_buf());
    for i in 0..160 {
        engine
            .capture(&format!(
                "Benchmark note {i} about [[Project Alpha]] and #bench latency"
            ))
            .unwrap();
    }
    for i in 0..20 {
        engine
            .create_note(
                &format!("Topic {i}"),
                &format!("Reference page {i} linking [[Project Alpha]]."),
                vec!["bench".to_string()],
                Vec::new(),
            )
            .unwrap();
    }
    for i in 0..20 {
        let cap = send_raw(
            &state,
            "POST",
            "/api/capture",
            &[("Authorization", &auth), ("Origin", &origin)],
            Some(&format!(r#"{{"text":"Bench task {i} #p1","kind":"task"}}"#)),
        );
        assert_eq!(cap.status, 200);
    }

    // Grab a task ref_id for toggle bench
    let tasks_resp = send_raw(
        &state,
        "GET",
        "/api/tasks",
        &[("Authorization", &auth)],
        None,
    );
    let ref_id = tasks_resp.json()["data"]["tasks"][0]["ref_id"]
        .as_str()
        .unwrap()
        .to_string();

    // Warm up
    let _ = send_raw(&state, "GET", "/api/day", &[("Authorization", &auth)], None);
    let _ = send_raw(
        &state,
        "GET",
        "/api/search?q=Project",
        &[("Authorization", &auth)],
        None,
    );

    fn measure<F: FnMut(usize)>(label: &str, iters: usize, mut f: F) {
        let mut samples = Vec::with_capacity(iters);
        for i in 0..iters {
            let t0 = Instant::now();
            f(i);
            samples.push(t0.elapsed().as_secs_f64() * 1000.0);
        }
        samples.sort_by(|a, b| a.total_cmp(b));
        let p50 = samples[iters / 2];
        let p95 = samples[((iters as f64) * 0.95) as usize];
        let max = samples[iters - 1];
        println!("{label:<22} p50={p50:.3}ms  p95={p95:.3}ms  max={max:.3}ms");
    }

    let html_bytes = include_str!("../src/web/assets/index.html").len();
    let css_bytes = include_str!("../src/web/assets/app.css").len();
    let js_bytes = include_str!("../src/web/assets/app.js").len();
    println!(
        "Embedded web assets: index.html={html_bytes}B, app.css={css_bytes}B, app.js={js_bytes}B (total={}B)",
        html_bytes + css_bytes + js_bytes
    );

    measure("GET /", 100, |_| {
        let r = send_raw(&state, "GET", "/", &[], None);
        assert_eq!(r.status, 200);
    });
    measure("GET /api/state", 100, |_| {
        let r = send_raw(
            &state,
            "GET",
            "/api/state",
            &[("Authorization", &auth)],
            None,
        );
        assert_eq!(r.status, 200);
    });
    measure("GET /api/day", 100, |_| {
        let r = send_raw(&state, "GET", "/api/day", &[("Authorization", &auth)], None);
        assert_eq!(r.status, 200);
    });
    measure("GET /api/search", 100, |_| {
        let r = send_raw(
            &state,
            "GET",
            "/api/search?q=Project",
            &[("Authorization", &auth)],
            None,
        );
        assert_eq!(r.status, 200);
    });
    measure("POST /api/capture", 100, |i| {
        let r = send_raw(
            &state,
            "POST",
            "/api/capture",
            &[("Authorization", &auth), ("Origin", &origin)],
            Some(&format!(r#"{{"text":"Live bench note {i}"}}"#)),
        );
        assert_eq!(r.status, 200);
    });
    measure("POST /api/tasks/toggle", 100, |_| {
        let r = send_raw(
            &state,
            "POST",
            "/api/tasks/toggle",
            &[("Authorization", &auth), ("Origin", &origin)],
            Some(&json!({ "ref_id": ref_id }).to_string()),
        );
        assert_eq!(r.status, 200);
    });
}
