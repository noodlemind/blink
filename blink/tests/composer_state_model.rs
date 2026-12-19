#![allow(clippy::unwrap_used)]

use std::path::PathBuf;

use blink::adapters::graph::{NodeKind, NodeSummary};
use blink::adapters::meeting::{MeetingSection, MeetingSuggestion, MeetingSuggestionKind};
use blink::cli::composer::{
    ComposerCallbacks, ComposerMode, ComposerOutcome, ComposerState, FrameRenderer, KeyEvent,
    LinkPickerKind, ScopeKind, SearchItemKind, SearchPopupItem, TodoSuggestion,
};

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn gen_range(&mut self, upper: usize) -> usize {
        (self.next_u64() as usize) % upper
    }

    fn choose<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.gen_range(items.len())]
    }
}

struct FuzzCb;

impl ComposerCallbacks for FuzzCb {
    fn load_history(&mut self) -> Vec<String> {
        vec![
            "old entry".into(),
            "/today".into(),
            "/page Thin Core".into(),
        ]
    }

    fn live_search(&mut self, query: &str) -> Vec<SearchPopupItem> {
        if query.is_empty() {
            return Vec::new();
        }
        vec![SearchPopupItem {
            kind: SearchItemKind::Node,
            docid: String::new(),
            title: "Thin Core".into(),
            label: "zettel · 2 backlinks".into(),
            preview: String::new(),
        }]
    }

    fn suggest_nodes(&mut self, query: &str) -> Vec<NodeSummary> {
        let all = vec![
            NodeSummary {
                norm_key: "thin core".into(),
                zettel_id: Some("202612010900".into()),
                title: "Thin Core".into(),
                kind: NodeKind::Zettel,
                path: Some(PathBuf::from("notes/202612010900-thin-core.md")),
                aliases: vec!["TC".into()],
                backlink_count: 3,
            },
            NodeSummary {
                norm_key: "architecture".into(),
                zettel_id: Some("202612020900".into()),
                title: "Architecture".into(),
                kind: NodeKind::Zettel,
                path: Some(PathBuf::from("notes/202612020900-architecture.md")),
                aliases: Vec::new(),
                backlink_count: 1,
            },
        ];
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            all
        } else {
            all.into_iter()
                .filter(|n| n.norm_key.contains(&q))
                .collect()
        }
    }

    fn suggest_open_todos(&mut self, query: &str) -> Vec<TodoSuggestion> {
        let all = vec![TodoSuggestion {
            ref_id: "aa11bb22cc33dd44".into(),
            text: "Ship release".into(),
            date_label: "yesterday".into(),
        }];
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            all
        } else {
            all.into_iter()
                .filter(|t| t.text.to_ascii_lowercase().contains(&q))
                .collect()
        }
    }

    fn meet_suggestions(&mut self, query: &str) -> Vec<MeetingSuggestion> {
        let all = vec![MeetingSuggestion {
            kind: MeetingSuggestionKind::RecurringTitle {
                last_date: chrono::NaiveDate::from_ymd_opt(2026, 12, 9).unwrap(),
            },
            raw_title: "Design Sync".into(),
            display_title: "Design Sync".into(),
            date_label: "Dec 9".into(),
            meta: "10:00".into(),
        }];
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            all
        } else {
            all.into_iter()
                .filter(|m| m.display_title.to_ascii_lowercase().contains(&q))
                .collect()
        }
    }
}

fn type_str(state: &mut ComposerState, cb: &mut FuzzCb, text: &str) {
    for ch in text.chars() {
        let _ = state.apply_key(KeyEvent::Char(ch), cb);
    }
}

fn assert_state_and_render_invariants(state: &ComposerState, cols: usize, rows: usize) {
    assert!(
        state.cursor <= state.buffer.len(),
        "cursor {} out of bounds for len {}",
        state.cursor,
        state.buffer.len()
    );
    assert!(
        state.buffer.is_char_boundary(state.cursor),
        "cursor {} is not a UTF-8 char boundary in {:?}",
        state.cursor,
        state.buffer
    );

    for use_color in [false, true] {
        let mut renderer = FrameRenderer::with_color(use_color);
        let mut out = Vec::new();
        renderer
            .render_with_height(&mut out, state, cols, rows)
            .unwrap();
        assert!(
            std::str::from_utf8(&out).is_ok(),
            "rendered frame is not valid UTF-8"
        );
    }
}

fn verify_today_recovery_invariants(state: &mut ComposerState, cb: &mut FuzzCb, case_idx: usize) {
    state.set_mode(ComposerMode::Today {
        date: "Dec 10".into(),
    });
    state.set_draft(String::new());

    // Invariant A: switching back to Today resets all transient popup/edit/defer states.
    assert_eq!(state.picker_kind, None, "case {case_idx}");
    assert!(state.wiki_items.is_empty(), "case {case_idx}");
    assert!(state.done_items.is_empty(), "case {case_idx}");
    assert!(state.meet_items.is_empty(), "case {case_idx}");
    assert!(state.live_matches.is_empty(), "case {case_idx}");
    assert!(!state.is_inline_editing(), "case {case_idx}");
    assert!(!state.is_deferring(), "case {case_idx}");
    assert_eq!(state.task_date, None, "case {case_idx}");
    assert_eq!(state.task_recurrence, None, "case {case_idx}");

    // Invariant B: natural-language dates on plain notes always trigger & Esc keeps literal.
    type_str(state, cb, "deploy release next week");
    assert!(
        state.task_date.is_some(),
        "case {case_idx}: plain note failed to detect `next week`"
    );
    let _ = state.apply_key(KeyEvent::Esc, cb);
    assert!(
        state.task_date.is_none(),
        "case {case_idx}: Esc did not clear detected date"
    );
    assert_eq!(
        state.apply_key(KeyEvent::Enter, cb),
        ComposerOutcome::Submit("deploy release next week".into()),
        "case {case_idx}: Esc should keep date literal on submit"
    );

    type_str(state, cb, "call Alex tomorrow");
    assert!(
        state.task_date.is_some(),
        "case {case_idx}: task_date not detected after literal submit"
    );
    let ComposerOutcome::Submit(submitted) = state.apply_key(KeyEvent::Enter, cb) else {
        panic!("case {case_idx}: expected Submit for dated note");
    };
    assert!(
        submitted.contains("call Alex [[20"),
        "case {case_idx}: unexpected submitted text: {submitted}"
    );

    // Invariant C: trailing `/meet` preserves natural date text for meeting parser.
    type_str(state, cb, "sync tomorrow 10:00 /meet");
    assert!(state.task_date.is_none(), "case {case_idx}");
    assert_eq!(
        state.apply_key(KeyEvent::Enter, cb),
        ComposerOutcome::Submit("/meet sync tomorrow 10:00".into()),
        "case {case_idx}: trailing /meet mangled tomorrow"
    );

    // Invariant D: `/page Thi` opens LinkPickerKind::Page and Enter submits `/page Thin Core`.
    type_str(state, cb, "/page Thi");
    assert_eq!(
        state.picker_kind,
        Some(LinkPickerKind::Page),
        "case {case_idx}: /page did not open page picker"
    );
    assert_eq!(
        state.apply_key(KeyEvent::Enter, cb),
        ComposerOutcome::Submit("/page Thin Core".into()),
        "case {case_idx}: /page Enter did not submit chosen page"
    );
}

#[test]
fn composer_state_machine_fuzzer_enforces_mode_cursor_date_and_picker_invariants() {
    let mut rng = Rng::new(0xB11C_2026_1210_AA55);
    let snippets = [
        "note next week",
        "[[Thi",
        "#tag",
        "@Alex",
        "/page Arc",
        "/done ",
        "/meet Design",
        "?thin",
        "[] todo tomorrow",
        "sync tomorrow 10:00 /meet",
        "café — naïve 🚀",
        "café — naïve 🚀 tomorrow",
        "日本語タスク next week",
        "\\nmultiline",
    ];
    let keys = [
        KeyEvent::Left,
        KeyEvent::Right,
        KeyEvent::WordLeft,
        KeyEvent::WordRight,
        KeyEvent::AltLeft,
        KeyEvent::AltRight,
        KeyEvent::Home,
        KeyEvent::End,
        KeyEvent::Up,
        KeyEvent::Down,
        KeyEvent::Backspace,
        KeyEvent::Delete,
        KeyEvent::DeleteWordRight,
        KeyEvent::CtrlC,
        KeyEvent::CtrlD,
        KeyEvent::CtrlE,
        KeyEvent::CtrlG,
        KeyEvent::CtrlZ,
        KeyEvent::CtrlU,
        KeyEvent::CtrlW,
        KeyEvent::CtrlK,
        KeyEvent::CtrlR,
        KeyEvent::CtrlS,
        KeyEvent::Tab,
        KeyEvent::BackTab,
        KeyEvent::Esc,
        KeyEvent::Newline,
        KeyEvent::Enter,
    ];

    for case_idx in 0..80 {
        let mut state = ComposerState::new("Dec 10".into());
        let mut cb = FuzzCb;
        let steps = 20 + rng.gen_range(30);

        for _ in 0..steps {
            match rng.gen_range(15) {
                0 => {
                    state.set_mode(ComposerMode::Node {
                        title: "Architecture".into(),
                        path: Some(PathBuf::from("notes/arch.md")),
                        backlinks: 2,
                        unlinked: 1,
                    });
                }
                1 => {
                    state.set_mode(ComposerMode::Zoom {
                        date_label: "Dec 10".into(),
                        path: PathBuf::from("2026-12-10.md"),
                        parent_line: 3,
                        parent_preview: "Parent item".into(),
                    });
                }
                2 => {
                    state.set_mode(ComposerMode::Meeting {
                        title: "Design Sync".into(),
                        section: MeetingSection::Notes,
                        date_label: "Dec 10".into(),
                        time_label: Some("10:00".into()),
                        indent_level: 1,
                    });
                }
                3 => {
                    state.set_mode(ComposerMode::Day {
                        iso_date: "2026-12-11".into(),
                        label: "Fri, Dec 11".into(),
                    });
                }
                4 => {
                    state.set_mode(ComposerMode::Scope {
                        kind: ScopeKind::Tasks,
                        total_count: 3,
                        visible_count: 2,
                    });
                }
                5 => {
                    state.enter_scope_defer("a1b2c3d4".into(), "Ship release".into());
                }
                6 => {
                    let _ = state.open_page_picker(&mut cb);
                }
                7 => {
                    let _ = state.open_done_picker(&mut cb);
                }
                8 => {
                    let items = cb.meet_suggestions("");
                    let _ = state.open_meet_picker(items);
                }
                9 => {
                    state.open_live_search();
                }
                10 => {
                    state.enter_inline_edit("edit".into(), "draft tomorrow".into(), false, &mut cb);
                }
                11 | 12 => {
                    let s = *rng.choose(&snippets);
                    match rng.gen_range(3) {
                        0 => {
                            let _ = state.apply_key(KeyEvent::Paste(s.to_string()), &mut cb);
                        }
                        1 => {
                            let _ = state.apply_key(KeyEvent::TypeBurst(s.to_string()), &mut cb);
                        }
                        _ => type_str(&mut state, &mut cb, s),
                    }
                }
                _ => {
                    let k = rng.choose(&keys).clone();
                    let _ = state.apply_key(k, &mut cb);
                }
            }

            let cols = 32 + rng.gen_range(90);
            let rows = 10 + rng.gen_range(24);
            assert_state_and_render_invariants(&state, cols, rows);
        }

        verify_today_recovery_invariants(&mut state, &mut cb, case_idx);
        assert_state_and_render_invariants(&state, 80, 24);
    }
}

#[test]
fn composer_handles_multibyte_date_spans_scope_defer_ctrl_r_and_wide_char_wrap_rows() {
    let mut state = ComposerState::new("Dec 10".into());
    let mut cb = FuzzCb;

    // Multi-byte UTF-8 before natural date span must render without slice boundary panics.
    type_str(&mut state, &mut cb, "café — naïve 🚀 tomorrow");
    assert!(state.task_date.is_some());
    assert_state_and_render_invariants(&state, 32, 12);

    // Scope defer lifecycle via enter_scope_defer and Ctrl+G exit.
    state.set_mode(ComposerMode::Scope {
        kind: ScopeKind::Tasks,
        total_count: 1,
        visible_count: 1,
    });
    state.enter_scope_defer("deadbeef".into(), "Ship".into());
    assert!(state.is_deferring());
    type_str(&mut state, &mut cb, "next week");
    assert_eq!(
        state.apply_key(KeyEvent::CtrlG, &mut cb),
        ComposerOutcome::OpenEditor("next week".into())
    );
    assert!(!state.is_deferring());

    // Ctrl+R in Today mode is a safe Continue/no-op when not in Tasks scope.
    state.set_mode(ComposerMode::Today {
        date: "Dec 10".into(),
    });
    assert_eq!(
        state.apply_key(KeyEvent::CtrlR, &mut cb),
        ComposerOutcome::Continue
    );

    // Wide CJK char at column `width - 1` (width=32, prompt_cols=4 -> 27 ASCII + "中")
    // wraps "中" to row 1 cols 0..2, so cursor moves up 2 rows from bottom status bar (CSI 2A)
    // and horizontally right 2 columns (CSI 2C).
    state.set_draft(format!("{}中", "a".repeat(27)));
    let mut renderer = FrameRenderer::with_color(false);
    let mut out = Vec::new();
    renderer
        .render_with_height(&mut out, &state, 32, 24)
        .unwrap();
    let rendered = String::from_utf8(out).unwrap();
    assert!(
        rendered.contains("\x1b[2A\r\x1b[2C"),
        "expected wide-char wrap cursor positioning at row+1 col 2, got: {rendered:?}"
    );
}
