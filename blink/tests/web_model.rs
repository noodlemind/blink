#![allow(clippy::unwrap_used)]
#![cfg(feature = "web")]

use std::collections::{BTreeMap, HashSet, VecDeque};

use blink::engine::Blink;
use blink::web::api::{handle_request, WebState};
use blink::web::http::HttpRequest;
use blink::web::security::{
    authenticate, has_disallowed_origin, validate_fetch_metadata, validate_host,
    validate_origin_for_mutation,
};
use chrono::Local;
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum RefTag {
    R1,
    R2,
    R3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Nb {
    Active,
    Work,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum LineItem {
    Note(u8),
    Task { id: RefTag, done: bool },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct UndoEntry {
    notebook: Nb,
    expect_rev: u8,
    prev_lines: Vec<LineItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct WebModelState {
    lines: Vec<LineItem>,
    rev: u8,
    ref_hints: BTreeMap<RefTag, usize>,
    synced_rev: u8,
    undo: Option<UndoEntry>,
    next_fresh_ref: u8,
    next_note_id: u8,
    tab_notebook: Nb,
    server_default_notebook: Nb,
    work_rev: u8,
}

impl WebModelState {
    fn initial() -> Self {
        Self {
            lines: vec![
                LineItem::Task {
                    id: RefTag::R1,
                    done: false,
                },
                LineItem::Note(1),
            ],
            rev: 1,
            ref_hints: BTreeMap::new(),
            synced_rev: 1,
            undo: None,
            next_fresh_ref: 0,
            next_note_id: 2,
            tab_notebook: Nb::Active,
            server_default_notebook: Nb::Active,
            work_rev: 1,
        }
    }

    fn ref_count(&self, target: RefTag) -> usize {
        self.lines
            .iter()
            .filter(|line| matches!(line, LineItem::Task { id, .. } if *id == target))
            .count()
    }
}

fn check_invariants(s: &WebModelState) {
    // Invariant 1 & 2: Whenever synced, ref_hints contains ONLY globally unique refs
    // (across both open and done tasks) pointing to the exact Task line with matching RefTag.
    if s.synced_rev == s.rev {
        for (&r, &idx) in &s.ref_hints {
            assert_eq!(
                s.ref_count(r),
                1,
                "synced ref_hints must never retain duplicate ref {r:?}: {s:?}"
            );
            assert!(
                matches!(s.lines.get(idx), Some(LineItem::Task { id, .. }) if *id == r),
                "synced ref_hints[{r:?}] = {idx} points to wrong line: {s:?}"
            );
        }
    }
    // Invariant 3: Store rev is strictly monotonic >= 1 and bounded in finite model.
    assert!(s.rev >= 1);
    assert!(s.synced_rev <= s.rev);
    // Invariant 4: Tab undo entry always belongs to the tab's currently bound notebook.
    if let Some(undo) = &s.undo {
        assert_eq!(
            undo.notebook, s.tab_notebook,
            "undo entry leaked across notebook switch: {s:?}"
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SecCase {
    Valid,
    BadHost,
    CrossSiteFetch,
    BadOrigin,
    BadOriginGet,
    Unauthenticated,
    BearerCookieConfusion,
}

fn security_allows(case: SecCase) -> bool {
    const PORT: u16 = 4173;
    const BEARER_TOKEN: &str = "model-bearer-token";
    const COOKIE_TOKEN: &str = "model-cookie-token";

    let mut headers = vec![
        ("host".to_string(), format!("127.0.0.1:{PORT}")),
        ("origin".to_string(), format!("http://127.0.0.1:{PORT}")),
        ("sec-fetch-site".to_string(), "same-origin".to_string()),
        (
            "cookie".to_string(),
            format!("blink_session={COOKIE_TOKEN}"),
        ),
    ];
    let method = match case {
        SecCase::BadOriginGet => "GET",
        _ => "POST",
    };
    let path = match case {
        SecCase::BadOriginGet => "/api/state",
        _ => "/api/doc",
    };

    match case {
        SecCase::Valid => {}
        SecCase::BadHost => {
            headers[0].1 = format!("evil.example:{PORT}");
        }
        SecCase::CrossSiteFetch => {
            headers[2].1 = "cross-site".to_string();
        }
        SecCase::BadOrigin | SecCase::BadOriginGet => {
            headers[1].1 = "https://evil.example".to_string();
        }
        SecCase::Unauthenticated => {
            headers.pop();
        }
        SecCase::BearerCookieConfusion => {
            headers.pop();
            headers.push((
                "authorization".to_string(),
                format!("Bearer {COOKIE_TOKEN}"),
            ));
        }
    }

    let req = HttpRequest {
        method: method.to_string(),
        path: path.to_string(),
        raw_query: String::new(),
        query: Vec::new(),
        headers: headers.into_iter().collect(),
        body: Vec::new(),
    };

    if !validate_host(req.header("host"), PORT) {
        return false;
    }
    if !validate_fetch_metadata(&req, true) {
        return false;
    }
    if has_disallowed_origin(&req, PORT) {
        return false;
    }
    let (authed, via_bearer) = authenticate(&req, BEARER_TOKEN, COOKIE_TOKEN);
    if !authed {
        return false;
    }
    validate_origin_for_mutation(&req, PORT, via_bearer)
}

fn sync_ref_hints_all(s: &mut WebModelState) {
    // Models both GET /api/day and GET /api/tasks?include_done=0 scanning ALL tasks
    // (open and done) so duplicate refs across done/open tasks never poison ref_hints.
    let mut counts: BTreeMap<RefTag, usize> = BTreeMap::new();
    for line in &s.lines {
        if let LineItem::Task { id, .. } = line {
            *counts.entry(*id).or_insert(0) += 1;
        }
    }
    for (idx, line) in s.lines.iter().enumerate() {
        if let LineItem::Task { id, .. } = line {
            if counts.get(id).copied() == Some(1) {
                s.ref_hints.insert(*id, idx);
            } else {
                s.ref_hints.remove(id);
            }
        }
    }
    s.synced_rev = s.rev;
}

fn step_list_day(mut s: WebModelState) -> WebModelState {
    sync_ref_hints_all(&mut s);
    s
}

fn step_list_tasks_open_only(mut s: WebModelState) -> WebModelState {
    sync_ref_hints_all(&mut s);
    s
}

fn step_cli_prepend(mut s: WebModelState) -> Option<WebModelState> {
    if s.lines.len() >= 4 || s.rev >= 7 {
        return None;
    }
    let note_id = s.next_note_id;
    s.next_note_id += 1;
    s.lines.insert(0, LineItem::Note(note_id));
    s.rev += 1;
    Some(s)
}

fn step_external_duplicate(
    mut s: WebModelState,
    target: RefTag,
    done: bool,
) -> Option<WebModelState> {
    if s.lines.len() >= 4 || s.rev >= 7 || s.ref_count(target) >= 2 {
        return None;
    }
    s.lines.push(LineItem::Task { id: target, done });
    s.rev += 1;
    Some(s)
}

fn step_web_capture(mut s: WebModelState) -> Option<WebModelState> {
    if s.tab_notebook != Nb::Active || s.lines.len() >= 4 || s.rev >= 7 {
        return None;
    }
    let prev_lines = s.lines.clone();
    let note_id = s.next_note_id;
    s.next_note_id += 1;
    s.lines.push(LineItem::Note(note_id));
    s.rev += 1;
    // Post-capture revision is recorded as expect_rev while pre-capture snapshot supplies prev_lines.
    s.undo = Some(UndoEntry {
        notebook: s.tab_notebook,
        expect_rev: s.rev,
        prev_lines,
    });
    Some(s)
}

fn step_other_tab_switches_default(mut s: WebModelState) -> Option<WebModelState> {
    if s.server_default_notebook == Nb::Work {
        return None;
    }
    s.server_default_notebook = Nb::Work;
    // Tab bound to Nb::Active via X-Blink-Notebook keeps its own state untouched.
    Some(s)
}

fn step_tab_switches_notebook(mut s: WebModelState) -> Option<WebModelState> {
    let next_nb = match s.tab_notebook {
        Nb::Active => Nb::Work,
        Nb::Work => Nb::Active,
    };
    s.tab_notebook = next_nb;
    s.server_default_notebook = next_nb;
    s.undo = None;
    if next_nb == Nb::Work && s.work_rev < 2 {
        s.work_rev = 2;
    }
    Some(s)
}

fn step_web_toggle(mut s: WebModelState, target: RefTag) -> Option<WebModelState> {
    if s.tab_notebook != Nb::Active || s.rev >= 7 {
        return None;
    }
    let before = s.clone();
    let mut mutated_idx = None;

    if let Some(&hint_idx) = s.ref_hints.get(&target) {
        if let Some(LineItem::Task { id, done }) = s.lines.get_mut(hint_idx) {
            if *id == target {
                *done = !*done;
                mutated_idx = Some(hint_idx);
            } else {
                s.ref_hints.remove(&target);
            }
        } else {
            s.ref_hints.remove(&target);
        }
    }

    if mutated_idx.is_none() {
        let matches: Vec<usize> = s
            .lines
            .iter()
            .enumerate()
            .filter_map(|(i, l)| {
                matches!(l, LineItem::Task { id, .. } if *id == target).then_some(i)
            })
            .collect();

        if matches.len() == 1 {
            let idx = matches[0];
            if let LineItem::Task { done, .. } = &mut s.lines[idx] {
                *done = !*done;
                mutated_idx = Some(idx);
                s.ref_hints.insert(target, idx);
            }
        } else if matches.len() > 1 {
            if s.next_fresh_ref >= 2 {
                return None;
            }
            for &dup_idx in &matches[1..] {
                let fresh = if s.next_fresh_ref == 0 {
                    s.next_fresh_ref = 1;
                    RefTag::R2
                } else {
                    s.next_fresh_ref = 2;
                    RefTag::R3
                };
                if let LineItem::Task { id, .. } = &mut s.lines[dup_idx] {
                    *id = fresh;
                }
            }
            let idx = matches[0];
            if let LineItem::Task { done, .. } = &mut s.lines[idx] {
                *done = !*done;
                mutated_idx = Some(idx);
                s.ref_hints.insert(target, idx);
            }
        }
    }

    let idx = mutated_idx?;
    assert_eq!(s.lines.len(), before.lines.len());
    for (i, (lhs, rhs)) in before.lines.iter().zip(s.lines.iter()).enumerate() {
        if i != idx {
            match (lhs, rhs) {
                (LineItem::Note(a), LineItem::Note(b)) => assert_eq!(a, b),
                (LineItem::Task { id: ia, done: da }, LineItem::Task { id: ib, done: db }) => {
                    assert_eq!(da, db, "unrelated task at line {i} mutated!");
                    if *ia != *ib {
                        assert_eq!(*ia, target);
                    }
                }
                _ => panic!("line {i} changed kind"),
            }
        } else {
            match (lhs, rhs) {
                (LineItem::Task { id: ia, done: da }, LineItem::Task { id: ib, done: db }) => {
                    assert_eq!(*ia, target);
                    assert_eq!(*ib, target);
                    assert_eq!(*db, !*da);
                }
                _ => panic!("mutated line {i} is not target task {target:?}"),
            }
        }
    }

    s.rev += 1;
    Some(s)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UndoOutcome {
    Succeeded,
    Conflict,
    SecurityRejected,
}

fn step_web_cas_undo(mut s: WebModelState, sec: SecCase) -> Option<(WebModelState, UndoOutcome)> {
    let undo = s.undo.clone()?;
    if !security_allows(sec) {
        return Some((s, UndoOutcome::SecurityRejected));
    }
    if undo.notebook != s.tab_notebook || s.rev != undo.expect_rev {
        return Some((s, UndoOutcome::Conflict));
    }
    if s.rev >= 7 {
        return None;
    }
    s.lines = undo.prev_lines;
    s.rev += 1;
    s.undo = None;
    s.ref_hints.clear();
    Some((s, UndoOutcome::Succeeded))
}

#[test]
fn exhaustive_web_bfs_model_check_proves_all_invariants() {
    assert!(security_allows(SecCase::Valid));
    for rejected in [
        SecCase::BadHost,
        SecCase::CrossSiteFetch,
        SecCase::BadOrigin,
        SecCase::BadOriginGet,
        SecCase::Unauthenticated,
        SecCase::BearerCookieConfusion,
    ] {
        assert!(
            !security_allows(rejected),
            "security validator unexpectedly allowed {rejected:?}"
        );
    }

    let init = WebModelState::initial();
    check_invariants(&init);

    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    visited.insert(init.clone());
    queue.push_back(init);

    let mut transitions = 0usize;
    let mut undo_succeeded_count = 0usize;
    let mut undo_conflict_count = 0usize;
    let mut security_rejected_count = 0usize;
    let max_states = 80_000usize;

    while let Some(cur) = queue.pop_front() {
        check_invariants(&cur);

        let mut next_states = Vec::new();
        next_states.push(step_list_day(cur.clone()));
        next_states.push(step_list_tasks_open_only(cur.clone()));
        if let Some(s) = step_cli_prepend(cur.clone()) {
            next_states.push(s);
        }
        if let Some(s) = step_other_tab_switches_default(cur.clone()) {
            next_states.push(s);
        }
        if let Some(s) = step_tab_switches_notebook(cur.clone()) {
            next_states.push(s);
        }
        for r in [RefTag::R1, RefTag::R2] {
            for done in [false, true] {
                if let Some(s) = step_external_duplicate(cur.clone(), r, done) {
                    next_states.push(s);
                }
            }
            if let Some(s) = step_web_toggle(cur.clone(), r) {
                next_states.push(s);
            }
        }
        if let Some(s) = step_web_capture(cur.clone()) {
            next_states.push(s);
        }
        for sec in [
            SecCase::Valid,
            SecCase::BadHost,
            SecCase::CrossSiteFetch,
            SecCase::BadOrigin,
            SecCase::BadOriginGet,
            SecCase::Unauthenticated,
            SecCase::BearerCookieConfusion,
        ] {
            if let Some((s, outcome)) = step_web_cas_undo(cur.clone(), sec) {
                match outcome {
                    UndoOutcome::Succeeded => undo_succeeded_count += 1,
                    UndoOutcome::Conflict => undo_conflict_count += 1,
                    UndoOutcome::SecurityRejected => security_rejected_count += 1,
                }
                next_states.push(s);
            }
        }

        for nxt in next_states {
            transitions += 1;
            check_invariants(&nxt);
            if visited.insert(nxt.clone()) {
                assert!(
                    visited.len() <= max_states,
                    "state space exceeded {max_states}"
                );
                queue.push_back(nxt);
            }
        }
    }

    println!(
        "web_model BFS passed: {} states, {} transitions, {} undo successes, {} undo conflicts, {} security rejections",
        visited.len(),
        transitions,
        undo_succeeded_count,
        undo_conflict_count,
        security_rejected_count,
    );
    assert!(visited.len() > 200);
    assert!(undo_succeeded_count > 0, "BFS must exercise valid CAS undo");
    assert!(
        undo_conflict_count > 0,
        "BFS must exercise CAS undo 409 conflicts"
    );
    assert!(
        security_rejected_count > 0,
        "BFS must exercise security rejections"
    );
}

#[test]
fn model_guided_real_engine_ref_hints_shift_duplicates_and_cas_undo() {
    let tmp = tempfile::tempdir().unwrap();
    let engine = Blink::with_home(tmp.path().to_path_buf());
    let today = Local::now().date_naive();
    let state = WebState::new(
        tmp.path().to_path_buf(),
        "active".to_string(),
        None,
        "secret-token-value".to_string(),
        "bootstrap-token-value".to_string(),
        "cookie-token-value".to_string(),
        4173,
    );

    let send = |method: &str, path: &str, body: Option<Value>, extra: &[(&str, &str)]| {
        let mut req = HttpRequest {
            method: method.to_string(),
            path: path.to_string(),
            raw_query: String::new(),
            query: Vec::new(),
            headers: [
                ("host".to_string(), "127.0.0.1:4173".to_string()),
                (
                    "authorization".to_string(),
                    "Bearer secret-token-value".to_string(),
                ),
                ("origin".to_string(), "http://127.0.0.1:4173".to_string()),
            ]
            .into_iter()
            .collect(),
            body: body
                .map(|v| serde_json::to_vec(&v).unwrap())
                .unwrap_or_default(),
        };
        for (k, v) in extra {
            req.headers.insert(k.to_ascii_lowercase(), (*v).to_string());
        }
        handle_request(&state, &req)
    };

    // 1. Capture note Z -> immediate valid CAS undo using `expect_rev` succeeds and restores `""`.
    let cap_z = send(
        "POST",
        "/api/capture",
        Some(json!({"text":"Transient note"})),
        &[],
    );
    assert_eq!(cap_z.status, 200);
    let undo_z_json: Value = serde_json::from_slice(&cap_z.body).unwrap();
    let undo_z = undo_z_json["data"]["undo"].clone();
    assert!(undo_z["expect_rev"].is_string());

    let valid_undo = send(
        "PUT",
        "/api/doc",
        Some(json!({
            "rel_path": undo_z["rel_path"],
            "content": undo_z["prev_content"],
            "expect_rev": undo_z["expect_rev"],
        })),
        &[],
    );
    assert_eq!(valid_undo.status, 200);

    // 2. Capture task A via Web.
    let cap_a = send(
        "POST",
        "/api/capture",
        Some(json!({"text":"[ ] Alpha task"})),
        &[],
    );
    assert_eq!(cap_a.status, 200);
    let undo_json: Value = serde_json::from_slice(&cap_a.body).unwrap();
    let undo = undo_json["data"]["undo"].clone();

    let day1 = send("GET", "/api/day", None, &[]);
    assert_eq!(day1.status, 200);
    let d1_json: Value = serde_json::from_slice(&day1.body).unwrap();
    let ref_a = d1_json["data"]["tasks"][0]["ref_id"]
        .as_str()
        .unwrap()
        .to_string();

    // 3. External CLI prepends a line to the same daily file BEFORE the task, shifting line numbers.
    let daily_path = engine.substrate().paths().daily_file_for(today);
    let existing = std::fs::read_to_string(&daily_path).unwrap();
    let shifted = format!("- 00:00 Prepended externally\n{existing}");
    blink_core::fs_safe::write_file_atomic_contained(
        &engine.substrate().paths().notebook_dir,
        &daily_path,
        shifted.as_bytes(),
        false,
    )
    .unwrap();

    // Web ref_hints points to the stale line before the prepend; toggle must fall back to scan.
    let tog = send(
        "POST",
        "/api/tasks/toggle",
        Some(json!({"ref_id": ref_a})),
        &[],
    );
    assert_eq!(tog.status, 200);
    let tog_json: Value = serde_json::from_slice(&tog.body).unwrap();
    assert_eq!(tog_json["data"]["done"], true);

    let after_toggle = std::fs::read_to_string(&daily_path).unwrap();
    assert!(after_toggle.contains("- 00:00 Prepended externally"));
    assert!(after_toggle.contains("[x] Alpha task"));

    // 4. Stale Web undo CAS fails with 409 rather than clobbering external prepend + toggle.
    let undo_put = send(
        "PUT",
        "/api/doc",
        Some(json!({
            "rel_path": undo["rel_path"],
            "content": undo["prev_content"],
            "expect_rev": undo["expect_rev"],
        })),
        &[],
    );
    assert_eq!(undo_put.status, 409);

    // Null/omitted expect_rev on an existing file also fails with 409.
    let unguarded_put = send(
        "PUT",
        "/api/doc",
        Some(json!({
            "rel_path": undo["rel_path"],
            "content": "clobbered",
            "expect_rev": null,
        })),
        &[],
    );
    assert_eq!(unguarded_put.status, 409);

    let after_rejected_undo = std::fs::read_to_string(&daily_path).unwrap();
    assert!(after_rejected_undo.contains("[x] Alpha task"));

    // 5. Duplicate embedded ref across a done task and an open task:
    //    GET /api/tasks?include_done=0 must not poison ref_hints, and toggling migrates the duplicate.
    let with_dup = format!("{after_rejected_undo}- [ ] Cloned task ^{ref_a}\n");
    blink_core::fs_safe::write_file_atomic_contained(
        &engine.substrate().paths().notebook_dir,
        &daily_path,
        with_dup.as_bytes(),
        false,
    )
    .unwrap();

    let open_tasks = send("GET", "/api/tasks", None, &[]);
    assert_eq!(open_tasks.status, 200);
    let open_json: Value = serde_json::from_slice(&open_tasks.body).unwrap();
    assert_eq!(open_json["data"]["tasks"].as_array().unwrap().len(), 1);

    let day_dup = send("GET", "/api/day", None, &[]);
    assert_eq!(day_dup.status, 200);
    assert_eq!(std::fs::read_to_string(&daily_path).unwrap(), with_dup);
    let dup_json: Value = serde_json::from_slice(&day_dup.body).unwrap();
    let cloned_ref = dup_json["data"]["tasks"][1]["ref_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(cloned_ref, ref_a);

    let tog_dup = send(
        "POST",
        "/api/tasks/toggle",
        Some(json!({"ref_id": cloned_ref})),
        &[],
    );
    assert_eq!(tog_dup.status, 200);
    let migrated_content = std::fs::read_to_string(&daily_path).unwrap();
    assert_eq!(
        migrated_content.matches(&format!("^{ref_a}")).count(),
        1,
        "duplicate ref must migrate to unique IDs on toggle"
    );

    // 6. Cross-tab notebook isolation: another tab switches default to `work`,
    //    while `X-Blink-Notebook: active` keeps reading/writing `active`.
    let sw = send(
        "POST",
        "/api/notebook",
        Some(json!({"name": "work", "create": true})),
        &[],
    );
    assert_eq!(sw.status, 200);
    let tab_active_meta = send("GET", "/api/meta", None, &[("X-Blink-Notebook", "active")]);
    assert_eq!(tab_active_meta.status, 200);
    assert_eq!(
        serde_json::from_slice::<Value>(&tab_active_meta.body).unwrap()["data"]["active_notebook"],
        "active"
    );

    // 7. Security fail-closed before auth.
    let bad_sec = send(
        "POST",
        "/api/capture",
        Some(json!({"text":"evil"})),
        &[("sec-fetch-site", "cross-site")],
    );
    assert_eq!(bad_sec.status, 403);
}
