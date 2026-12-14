#![allow(clippy::unwrap_used)]
#![cfg(feature = "web")]

use std::collections::{BTreeMap, HashSet, VecDeque};

use blink::engine::Blink;
use blink::web::api::{handle_request, WebState};
use blink::web::http::HttpRequest;
use chrono::Local;
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum RefTag {
    R1,
    R2,
    R3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum LineItem {
    Note(u8),
    Task { id: RefTag, done: bool },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct UndoEntry {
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
    // Invariant 1 & 2: Whenever synced (after WebListDay), ref_hints contains ONLY unique refs
    // pointing to the exact Task line with matching RefTag.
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
}

#[derive(Debug, Clone, Copy)]
enum SecCase {
    Valid,
    BadHost,
    CrossSiteFetch,
    BadOrigin,
    Unauthenticated,
}

fn security_allows(case: SecCase) -> bool {
    matches!(case, SecCase::Valid)
}

fn step_list_day(mut s: WebModelState) -> WebModelState {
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
    s
}

fn step_cli_prepend(mut s: WebModelState) -> Option<WebModelState> {
    if s.lines.len() >= 4 || s.rev >= 7 {
        return None;
    }
    let note_id = s.next_note_id;
    s.next_note_id += 1;
    // External CLI prepend shifts every task index WITHOUT updating Web ref_hints or synced_rev!
    s.lines.insert(0, LineItem::Note(note_id));
    s.rev += 1;
    Some(s)
}

fn step_external_duplicate(mut s: WebModelState, target: RefTag) -> Option<WebModelState> {
    if s.lines.len() >= 4 || s.rev >= 7 || s.ref_count(target) >= 2 {
        return None;
    }
    s.lines.push(LineItem::Task {
        id: target,
        done: false,
    });
    s.rev += 1;
    Some(s)
}

fn step_web_capture(mut s: WebModelState) -> Option<WebModelState> {
    if s.lines.len() >= 4 || s.rev >= 7 {
        return None;
    }
    s.undo = Some(UndoEntry {
        expect_rev: s.rev,
        prev_lines: s.lines.clone(),
    });
    let note_id = s.next_note_id;
    s.next_note_id += 1;
    s.lines.push(LineItem::Note(note_id));
    s.rev += 1;
    // Capture calls invalidate_sync(), not refreshing SQLite synchronously.
    Some(s)
}

fn step_web_toggle(mut s: WebModelState, target: RefTag) -> Option<WebModelState> {
    if s.rev >= 7 {
        return None;
    }
    let before = s.clone();
    let mut mutated_idx = None;

    // 1. Exact ref hint check (`mutate_checkbox_at_hint`)
    if let Some(&hint_idx) = s.ref_hints.get(&target) {
        if let Some(LineItem::Task { id, done }) = s.lines.get_mut(hint_idx) {
            if *id == target {
                *done = !*done;
                mutated_idx = Some(hint_idx);
            } else {
                // Stale hint mismatch! Invalidate hint and fall back to scan.
                s.ref_hints.remove(&target);
            }
        } else {
            s.ref_hints.remove(&target);
        }
    }

    // 2. Fallback scan (`mutate_checkbox_by_ref`)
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
            // Migrate duplicates on demand (`migrate_refs`)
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
    // Invariant: ONLY the targeted task changed its `done` bit (or duplicate migration happened);
    // never a note or unrelated line (`Inv_NoWrongLineMutation`).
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

fn step_web_cas_undo(mut s: WebModelState, sec: SecCase) -> Option<WebModelState> {
    let undo = s.undo.clone()?;
    if !security_allows(sec) {
        // Security boundary fails closed: no disk mutation
        return Some(s);
    }
    if s.rev != undo.expect_rev {
        // 409 Conflict: CAS refuses stale undo, disk untouched (`Inv_NoSilentCasClobber`)
        return Some(s);
    }
    if s.rev >= 7 {
        return None;
    }
    s.lines = undo.prev_lines;
    s.rev += 1;
    s.undo = None;
    s.ref_hints.clear();
    Some(s)
}

#[test]
fn exhaustive_web_bfs_model_check_proves_all_invariants() {
    let init = WebModelState::initial();
    check_invariants(&init);

    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    visited.insert(init.clone());
    queue.push_back(init);

    let mut transitions = 0usize;
    let max_states = 60_000usize;

    while let Some(cur) = queue.pop_front() {
        check_invariants(&cur);

        let mut next_states = Vec::new();
        next_states.push(step_list_day(cur.clone()));
        if let Some(s) = step_cli_prepend(cur.clone()) {
            next_states.push(s);
        }
        for r in [RefTag::R1, RefTag::R2] {
            if let Some(s) = step_external_duplicate(cur.clone(), r) {
                next_states.push(s);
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
            SecCase::Unauthenticated,
        ] {
            if let Some(s) = step_web_cas_undo(cur.clone(), sec) {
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
        "web_model BFS passed: explored {} reachable states and {} transitions with 0 invariant violations",
        visited.len(),
        transitions
    );
    assert!(visited.len() > 200);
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

    // 1. Capture note Z -> immediate valid CAS undo using `expect_rev` succeeds and restores `""`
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

    // 2. Capture task A via Web
    let cap_a = send(
        "POST",
        "/api/capture",
        Some(json!({"text":"[ ] Alpha task"})),
        &[],
    );
    assert_eq!(cap_a.status, 200);
    let undo_json: Value = serde_json::from_slice(&cap_a.body).unwrap();
    let undo = undo_json["data"]["undo"].clone();

    // Populate ref_hints via GET /api/day
    let day1 = send("GET", "/api/day", None, &[]);
    assert_eq!(day1.status, 200);
    let d1_json: Value = serde_json::from_slice(&day1.body).unwrap();
    let ref_a = d1_json["data"]["tasks"][0]["ref_id"]
        .as_str()
        .unwrap()
        .to_string();

    // 3. External CLI prepends a line to the same daily file BEFORE the task, shifting line numbers!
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

    // Web ref_hints now points to the stale line (before the prepend)!
    // Toggling MUST reject the stale hint and fall back to scan without touching the prepended line.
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

    // 4. Stale Web undo CAS MUST fail with 409 rather than clobbering the external prepend + toggle!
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

    // Null/omitted expect_rev on existing file MUST also fail with 409 (no silent clobber)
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

    // 4. Duplicate embedded ref on disk: GET /api/day must stay read-only & exclude duplicate from ref_hints,
    //    and toggle must migrate the duplicate cleanly.
    let with_dup = format!("{after_rejected_undo}- [ ] Cloned task ^{ref_a}\n");
    blink_core::fs_safe::write_file_atomic_contained(
        &engine.substrate().paths().notebook_dir,
        &daily_path,
        with_dup.as_bytes(),
        false,
    )
    .unwrap();

    let day_dup = send("GET", "/api/day", None, &[]);
    assert_eq!(day_dup.status, 200);
    assert_eq!(std::fs::read_to_string(&daily_path).unwrap(), with_dup);
    let dup_json: Value = serde_json::from_slice(&day_dup.body).unwrap();
    let cloned_ref = dup_json["data"]["tasks"][1]["ref_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(cloned_ref, ref_a);

    // Toggling the disambiguated copy (`cloned_ref`) must reject any non-matching hint
    // and migrate the duplicated `^ref_a` line to a fresh unique ref!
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

    // 5. Security fail-closed before auth
    let bad_sec = send(
        "POST",
        "/api/capture",
        Some(json!({"text":"evil"})),
        &[("sec-fetch-site", "cross-site")],
    );
    assert_eq!(bad_sec.status, 403);
}
