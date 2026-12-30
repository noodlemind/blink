#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};

use blink::cli::repl::run_repl_with_io;
use blink::engine::{Blink, CheckboxListOptions, RecallOptions};

#[test]
fn prompt_appears_without_initializing_engine_on_quit_or_eof() {
    let called = AtomicBool::new(false);
    let mut out = Vec::new();
    run_repl_with_io(Cursor::new(b"/quit\n"), &mut out, || {
        called.store(true, Ordering::SeqCst);
        Blink::new()
    })
    .unwrap();
    assert!(!called.load(Ordering::SeqCst));
    assert_eq!(String::from_utf8(out).unwrap(), "\u{203a} ");

    let called_eof = AtomicBool::new(false);
    let mut out_eof = Vec::new();
    run_repl_with_io(Cursor::new(b""), &mut out_eof, || {
        called_eof.store(true, Ordering::SeqCst);
        Blink::new()
    })
    .unwrap();
    assert!(!called_eof.load(Ordering::SeqCst));
    assert_eq!(String::from_utf8(out_eof).unwrap(), "\u{203a} ");
}

#[test]
fn plain_text_captures_immediately_and_double_slash_escapes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();

    let input = b"kubernetes migration\nkubernetes follow up\n//literal slash note\n/quit\n";
    let mut out = Vec::new();
    run_repl_with_io(Cursor::new(&input[..]), &mut out, || {
        Blink::with_home(root.clone())
    })
    .unwrap();

    let text_out = String::from_utf8(out).unwrap();
    assert!(text_out.starts_with("\u{203a} \u{2713} #"));

    let eng = Blink::with_home(root);
    let hits = eng.recall("kubernetes", RecallOptions::default()).unwrap();
    assert_eq!(hits.len(), 2);

    let slash_hits = eng.recall("literal", RecallOptions::default()).unwrap();
    assert_eq!(slash_hits.len(), 1);
    assert!(slash_hits[0].body.contains("/literal slash note"));
}

#[test]
fn mistyped_slash_command_suggests_the_real_one() {
    let dir = tempfile::tempdir().unwrap();
    let mut out = Vec::new();
    run_repl_with_io(std::io::Cursor::new("/tdoay\n/zzzzzz\n"), &mut out, || {
        Blink::with_home(dir.path().to_path_buf())
    })
    .unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("/tdoay (did you mean /today?)"), "{text}");
    assert!(text.contains("/zzzzzz (try /help)"), "{text}");
}

#[test]
fn unknown_slash_command_does_not_capture() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();

    let input = b"/bogus command\n/quit\n";
    let mut out = Vec::new();
    run_repl_with_io(Cursor::new(&input[..]), &mut out, || {
        Blink::with_home(root.clone())
    })
    .unwrap();

    let text_out = String::from_utf8(out).unwrap();
    assert!(text_out.contains("unknown command"));

    let eng = Blink::with_home(root);
    let hits = eng.recall("bogus", RecallOptions::default()).unwrap();
    assert!(hits.is_empty());
}

#[test]
fn repl_slash_commands_search_get_edit_delete_todo_meet_reindex_recover() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();

    let recovery_dir = root.join("state").join("recovery");
    std::fs::create_dir_all(&recovery_dir).unwrap();
    std::fs::write(recovery_dir.join("12345.buf"), "recovered point alpha\n").unwrap();

    let input = concat!(
        "/help\n",
        "alpha planning note\n",
        "/search alpha\n",
        "/get 1\n",
        "/edit 1 updated alpha note\n",
        "/recent\n",
        "/today\n",
        "/todo ship release\n",
        "/todo\n",
        "/done ship release\n",
        "/meet Sprint Sync\n",
        "agreed on rollout\n",
        "/todo write docs\n",
        "/end\n",
        "/meet Discard Me\n",
        "should vanish\n",
        "/cancel\n",
        "/recover\n",
        "/reindex\n",
        "/search updated\n",
        "/delete 1\n",
        "/search updated\n",
        "/quit\n"
    );

    let mut out = Vec::new();
    run_repl_with_io(Cursor::new(input.as_bytes()), &mut out, || {
        Blink::with_home(root.clone())
    })
    .unwrap();

    let text_out = String::from_utf8(out).unwrap();
    assert!(text_out.contains("[1] #"));
    assert!(text_out.contains("updated #"));
    assert!(text_out.contains("ship release"));
    assert!(text_out.contains("session: Sprint Sync"));
    assert!(text_out.contains("\u{1f4dd} \u{203a} "));
    assert!(text_out.contains("cancelled"));
    assert!(text_out.contains("recovered 1 sessions"));
    assert!(text_out.contains("reindexed "));
    assert!(text_out.contains("deleted"));
    assert!(text_out.contains("no matches"));

    let eng = Blink::with_home(root);
    let sprint_hits = eng.recall("rollout", RecallOptions::default()).unwrap();
    assert_eq!(sprint_hits.len(), 1);
    let recovered_hits = eng.recall("recovered", RecallOptions::default()).unwrap();
    assert_eq!(recovered_hits.len(), 1);
    let discarded = eng.recall("vanish", RecallOptions::default()).unwrap();
    assert!(discarded.is_empty());
}

#[test]
fn repl_roam_zoom_node_unlinked_promote_and_undo_workflows() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();

    let input = concat!(
        "Fleeting idea about [[Graph Thinking]]\n",
        "/search Graph Thinking\n",
        "/zoom 1\n",
        "nested insight under parent\n",
        "/today\n",
        "Plain text mention of Graph Thinking without brackets\n",
        "/open Graph Thinking\n",
        "/link u1\n",
        "/note Permanent Zettel\n",
        "Atomic body line appended directly to note\n",
        "/today\n",
        "Temporary mistake\n",
        "/undo\n",
        "Promote candidate\n",
        "/search Promote candidate\n",
        "/promote 1 Promoted Zettel\n",
        "/nodes\n",
        "/quit\n"
    );

    let mut out = Vec::new();
    run_repl_with_io(Cursor::new(input.as_bytes()), &mut out, || {
        Blink::with_home(root.clone())
    })
    .unwrap();

    let text_out = String::from_utf8(out).unwrap();
    assert!(text_out.contains("zoom: Fleeting idea"));
    assert!(text_out.contains("Linked References (1)"));
    assert!(text_out.contains("Unlinked References (1)"));
    assert!(text_out.contains("linked in"));
    assert!(text_out.contains("undone #"));
    assert!(text_out.contains("promoted #"));
    assert!(text_out.contains("[[Permanent Zettel]]"));
    assert!(text_out.contains("[[Promoted Zettel]]"));

    let eng = Blink::with_home(root);
    assert!(eng
        .recall("Temporary mistake", RecallOptions::default())
        .unwrap()
        .is_empty());
    let view = eng.open_node("Graph Thinking").unwrap();
    assert_eq!(view.linked.len(), 2);
    assert!(view.unlinked.is_empty());
}

#[test]
fn omnibar_recalls_existing_captures_new_and_strips_plus_plus() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();

    let input = concat!(
        "hello from local install\n",
        "local install\n",
        "++ local install note forced\n",
        "/search forced\n",
        "/quit\n"
    );

    let mut out = Vec::new();
    run_repl_with_io(Cursor::new(input.as_bytes()), &mut out, || {
        Blink::with_home(root.clone())
    })
    .unwrap();

    let text_out = String::from_utf8(out).unwrap();
    // Plain text captures. Search is /search. `++` is stripped before the note is stored.
    assert!(text_out.contains("[1] #"));
    assert!(text_out.contains("local install note forced"));
    assert!(!text_out.contains("++ local install note forced"));
    assert!(!text_out.contains("++"));

    let eng = Blink::with_home(root);
    let hits = eng
        .recall("local install", RecallOptions::default())
        .unwrap();
    assert_eq!(hits.len(), 3);
    assert!(hits
        .iter()
        .any(|hit| hit.body.contains("hello from local install")));
    assert!(hits
        .iter()
        .any(|hit| hit.body.contains("local install note forced")));
    assert!(hits.iter().all(|hit| !hit.body.contains("++")));
}

#[test]
fn page_connect_meet_feedback_and_tag_omnibar_work_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();

    let input = concat!(
        "Hello World!\n",
        "Just Testing untagged prose\n",
        "/today\n",
        "/meet Sprint Notes\n",
        "Discussed API rollout\n",
        "/link Hello World\n",
        "/tag #ops\n",
        "/end\n",
        "/page Hello World\n",
        "/connect u1\n",
        "/today\n",
        "[[Hello World]]\n",
        "/today\n",
        "#ops\n",
        "/today\n",
        "#brandnewtag\n",
        "/quit\n"
    );

    let mut out = Vec::new();
    run_repl_with_io(Cursor::new(input.as_bytes()), &mut out, || {
        Blink::with_home(root.clone())
    })
    .unwrap();

    let text_out = String::from_utf8(out).unwrap();
    assert!(!text_out.contains("tip: /get 1"));
    assert!(text_out.contains("Discussed API rollout [[Hello World]]"));
    assert!(text_out.contains("Discussed API rollout [[Hello World]] #ops"));
    assert!(text_out.contains("Linked References (1)"));
    assert!(text_out.contains("linked in"));
    assert!(text_out.contains("Linked References (2)"));
    for line in text_out.lines().filter(|l| l.starts_with('[')) {
        assert!(
            !line.contains("] #") || !line.contains(" - "),
            "unexpected stray dash in: {line}"
        );
    }

    let eng = Blink::with_home(root);
    let brand_new = eng
        .recall("#brandnewtag", RecallOptions::default())
        .unwrap();
    assert_eq!(brand_new.len(), 1);
    assert!(brand_new[0].body.contains("#brandnewtag"));
}

#[test]
fn brackets_links_future_day_and_mentions_work_in_repl() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();

    let input = concat!(
        "[] Testing\n",
        "Review SER Plan with @Sarah [[tomorrow]]\n",
        "Check https://confluence/domain/page/entity\n",
        "/todo\n",
        "/links confluence\n",
        "/day tomorrow\n",
        "Future scheduled discussion item\n",
        "/day tomorrow\n",
        "/today\n",
        "@Sarah\n",
        "/quit\n"
    );

    let mut out = Vec::new();
    run_repl_with_io(Cursor::new(input.as_bytes()), &mut out, || {
        Blink::with_home(root.clone())
    })
    .unwrap();

    let text_out = String::from_utf8(out).unwrap();
    assert!(text_out.contains("Testing"));
    assert!(text_out.contains("https://confluence/domain/page/entity"));
    assert!(text_out.contains("Future scheduled discussion item"));
    assert!(text_out.contains("Scheduled (1)"));
    assert!(text_out.contains("Review SER Plan with @Sarah"));
    assert!(text_out.contains("Linked References (1)"));

    let eng = Blink::with_home(root);
    let open = eng
        .list_open_checkboxes(blink::engine::CheckboxListOptions::default())
        .unwrap();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].text, "Testing");
}

#[test]
fn bare_mention_capture_then_partial_search_with_and_without_at() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();

    let input = concat!("@Michael\n", "/search mich\n", "/search @mich\n", "/quit\n");

    let mut out = Vec::new();
    run_repl_with_io(Cursor::new(input.as_bytes()), &mut out, || {
        Blink::with_home(root.clone())
    })
    .unwrap();

    let text_out = String::from_utf8(out).unwrap();
    let match_lines: Vec<&str> = text_out
        .lines()
        .filter(|l| l.contains("[1] #") && l.contains("@Michael"))
        .collect();
    assert_eq!(match_lines.len(), 2, "output was:\n{text_out}");
}

#[test]
fn multiword_bracketed_mentions_disambiguate_two_michaels_in_repl() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();

    let input = concat!(
        "Met @[Michael Simpson] about ETL\n",
        "Met @[Michael Chen] about Ghostty\n",
        "/search simpson\n",
        "/search @[Michael Chen]\n",
        "/page Michael Simpson\n",
        "/today\n",
        "@[Michael Chen]\n",
        "/today\n",
        "@[Brand New Person]\n",
        "/quit\n"
    );

    let mut out = Vec::new();
    run_repl_with_io(Cursor::new(input.as_bytes()), &mut out, || {
        Blink::with_home(root.clone())
    })
    .unwrap();

    let text_out = String::from_utf8(out).unwrap();
    assert!(text_out.contains("Michael Simpson"));
    assert!(text_out.contains("Michael Chen"));
    assert!(text_out.contains("Linked References (1)"));

    let eng = Blink::with_home(root);
    let nodes = eng.list_nodes("Michael", 10).unwrap();
    assert_eq!(nodes.len(), 2);
    let new_person = eng.open_node("Brand New Person").unwrap();
    assert_eq!(new_person.linked.len(), 1);
}

#[test]
fn inline_slash_day_and_wikilink_date_tasks_all_schedule_to_tomorrow() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();

    let input = concat!(
        "[ ] Testing to add a new task /tomorrow\n",
        "[ ] Another item to future date /day tomorrow\n",
        "[ ] What happens with [[tomorrow]]\n",
        "/day tomorrow\n",
        "/quit\n"
    );

    let mut out = Vec::new();
    run_repl_with_io(Cursor::new(input.as_bytes()), &mut out, || {
        Blink::with_home(root.clone())
    })
    .unwrap();

    let text_out = String::from_utf8(out).unwrap();
    assert!(
        text_out.contains("Scheduled (3)"),
        "output was:\n{text_out}"
    );

    let eng = Blink::with_home(root);
    let open = eng
        .list_open_checkboxes(blink::engine::CheckboxListOptions::default())
        .unwrap();
    assert_eq!(open.len(), 3);
}

#[test]
fn todoist_natural_dates_on_tasks_schedule_without_brackets_or_slashes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();

    let input = concat!(
        "[] Review SER plan tomorrow\n",
        "/todo Send report in 3 days\n",
        "/day tomorrow\n",
        "/day +3d\n",
        "/quit\n"
    );

    let mut out = Vec::new();
    run_repl_with_io(Cursor::new(input.as_bytes()), &mut out, || {
        Blink::with_home(root.clone())
    })
    .unwrap();

    let text_out = String::from_utf8(out).unwrap();
    assert!(
        text_out.contains("Review SER plan [[") && text_out.contains("Scheduled (1)"),
        "output was:\n{text_out}"
    );

    let eng = Blink::with_home(root);
    let tomorrow = chrono::Local::now().date_naive() + chrono::Duration::days(1);
    let in_3d = chrono::Local::now().date_naive() + chrono::Duration::days(3);
    assert_eq!(eng.open_day(tomorrow).unwrap().scheduled.len(), 1);
    assert_eq!(eng.open_day(in_3d).unwrap().scheduled.len(), 1);
}

#[test]
fn edit_and_usage_errors_never_claim_unknown_command() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();

    let input = concat!(
        "Follow up with @Michael\n",
        "/page michael\n",
        "/edit\n",
        "/edit michael\n",
        "/edit #b2dbb1\n",
        "/search\n",
        "/bogus\n",
        "/quit\n"
    );

    let mut out = Vec::new();
    run_repl_with_io(Cursor::new(input.as_bytes()), &mut out, || {
        Blink::with_home(root.clone())
    })
    .unwrap();

    let text_out = String::from_utf8(out).unwrap();
    let unknown_lines: Vec<&str> = text_out
        .lines()
        .filter(|l| l.contains("unknown command"))
        .collect();
    assert_eq!(unknown_lines.len(), 1, "output was:\n{text_out}");
    assert!(unknown_lines[0].contains("/bogus"));
    assert!(text_out.contains("interactive editor requires a terminal"));
    assert!(text_out.contains("usage: /edit <#id|n> <new text>"));
    assert!(text_out.contains("usage: /search <query>"));
}

#[test]
fn numbered_todo_substring_and_multi_index_done_reduce_friction() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();

    let input = concat!(
        "[] Testing first item\n",
        "[] Second item alpha\n",
        "[] Third item beta\n",
        "[] Fourth item gamma\n",
        "/todo\n",
        "/done 2,4\n",
        "/done Testing\n",
        "/done\n",
        "/quit\n"
    );

    let mut out = Vec::new();
    run_repl_with_io(Cursor::new(input.as_bytes()), &mut out, || {
        Blink::with_home(root.clone())
    })
    .unwrap();

    let text_out = String::from_utf8(out).unwrap();
    assert!(
        text_out.contains("[1] [ ] Testing first item"),
        "output:\n{text_out}"
    );
    assert!(
        text_out.contains("[4] [ ] Fourth item gamma"),
        "output:\n{text_out}"
    );
    assert!(
        text_out.contains("\u{2713} Second item alpha"),
        "output:\n{text_out}"
    );
    assert!(
        text_out.contains("\u{2713} Fourth item gamma"),
        "output:\n{text_out}"
    );
    assert!(
        text_out.contains("\u{2713} Testing first item"),
        "output:\n{text_out}"
    );
    assert!(
        text_out.contains("run /done 1 or /done <text>"),
        "output:\n{text_out}"
    );
    assert!(!text_out.contains("unknown command"), "output:\n{text_out}");

    // Complete remaining open item via index 1 populated by bare `/done`,
    // then test ambiguous `/done` printing numbered choices + `/done 1` completion.
    let input2 = concat!(
        "/done\n",
        "/done 1\n",
        "[] Check invoice A\n",
        "[] Check invoice B\n",
        "/done invoice\n",
        "/done 1\n",
        "/quit\n"
    );
    let mut out2 = Vec::new();
    run_repl_with_io(Cursor::new(input2.as_bytes()), &mut out2, || {
        Blink::with_home(root.clone())
    })
    .unwrap();
    let text_out2 = String::from_utf8(out2).unwrap();
    assert!(
        text_out2.contains("\u{2713} Third item beta"),
        "output:\n{text_out2}"
    );
    assert!(
        text_out2.contains("ambiguous \u{00b7} run /done 1"),
        "output:\n{text_out2}"
    );
    assert!(
        text_out2.contains("\u{2713} Check invoice A"),
        "output:\n{text_out2}"
    );

    let eng = Blink::with_home(root);
    let open = eng
        .list_open_checkboxes(blink::engine::CheckboxListOptions::default())
        .unwrap();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].text, "Check invoice B");
}

#[test]
fn zoomed_children_persist_and_render_in_today_zoom_search_and_survive_parent_edit() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();

    let input = concat!(
        "Follow up on Approval @Michael\n",
        "/today\n",
        "/zoom 1\n",
        "Adding more items under zoomed node\n",
        "Second zoomed child\n",
        "/today\n",
        "/zoom 1\n",
        "/today\n",
        "/search zoomed\n",
        "/today\n",
        "/edit 1 Follow up on Approval for New Tools @Michael\n",
        "/today\n",
        "/quit\n"
    );

    let mut out = Vec::new();
    run_repl_with_io(Cursor::new(input.as_bytes()), &mut out, || {
        Blink::with_home(root.clone())
    })
    .unwrap();

    let text_out = String::from_utf8(out).unwrap();
    // Both children appear in /today, when re-entering /zoom 1, in /search zoomed, and after editing parent #1.
    assert!(
        text_out.contains("Adding more items under zoomed node"),
        "output:\n{text_out}"
    );
    assert!(
        text_out.contains("Second zoomed child"),
        "output:\n{text_out}"
    );
    assert!(
        text_out.contains("Follow up on Approval for New Tools @Michael"),
        "output:\n{text_out}"
    );
    let child_occurrences = text_out
        .matches("Adding more items under zoomed node")
        .count();
    assert!(
        child_occurrences >= 4,
        "expected child in /today, /zoom 1, /search, and final /today (got {child_occurrences}):\n{text_out}"
    );
}

#[test]
fn immediate_capture_assigns_next_index_and_supports_bare_zoom() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();

    let input = concat!(
        "Item one\n",
        "/today\n",
        "Looks like I found a bug\n",
        "/zoom 2\n",
        "Nested details under bug\n",
        "/today\n",
        "Brand new parent\n",
        "/zoom\n",
        "Child via bare zoom\n",
        "/today\n",
        "/edit 2 Updated bug title\n",
        "/zoom 2\n",
        "/quit\n"
    );

    let mut out = Vec::new();
    run_repl_with_io(Cursor::new(input.as_bytes()), &mut out, || {
        Blink::with_home(root.clone())
    })
    .unwrap();

    let text_out = String::from_utf8(out).unwrap();
    assert!(
        text_out.contains("zoom: ") && text_out.contains("Looks like I found a bug"),
        "output:\n{text_out}"
    );
    assert!(
        text_out.contains("Nested details under bug"),
        "output:\n{text_out}"
    );
    assert!(
        text_out.contains("Child via bare zoom"),
        "output:\n{text_out}"
    );
    assert!(
        text_out.contains("zoom: ") && text_out.contains("Updated bug title"),
        "output:\n{text_out}"
    );
}

#[test]
fn qol_six_features_rollover_defer_recurrence_template_alias_nav_and_undo_redo() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();

    // Seed a prior-day task to verify rollover age badges, /defer, /undo, and /redo.
    let engine = Blink::with_home(root.clone());
    let yesterday = chrono::Local::now().date_naive() - chrono::Duration::days(1);
    engine
        .capture_raw_for_date(yesterday, "- [ ] Overdue yesterday task ^a1b2c3d4e5f60001")
        .unwrap();

    let input = concat!(
        // Feature #1 & #2: rollover age badge + /defer + /undo + /redo
        "/todo\n",
        "/defer 1 tomorrow\n",
        "/undo\n",
        "/redo\n",
        // Feature #3 & #2: recurring task completion spawns next occurrence + /undo + /redo
        "[] Standup every Monday at 9am\n",
        "/done Standup\n",
        "/undo\n",
        "/redo\n",
        // Feature #4: markdown template create, list, use
        "/template new standup\n",
        "/template\n",
        "/template standup\n",
        // Feature #6: page aliases + backlink resolution
        "/page SER Data Conversion Plan\n",
        "/alias SER\n",
        "/today\n",
        "[[SER]] review\n",
        "/page ser\n",
        // Feature #5: /back and /forward navigation jump stack
        "/today\n",
        "/zoom 1\n",
        "/back\n",
        "/forward\n",
        "/quit\n"
    );

    let mut out = Vec::new();
    run_repl_with_io(Cursor::new(input.as_bytes()), &mut out, || {
        Blink::with_home(root.clone())
    })
    .unwrap();

    let text_out = String::from_utf8(out).unwrap();
    let today = chrono::Local::now().date_naive();
    let tomorrow = today + chrono::Duration::days(1);

    assert!(
        text_out.contains("(yesterday)") && text_out.contains("Overdue yesterday task"),
        "expected rollover badge in /todo:\n{text_out}"
    );
    assert!(
        text_out.contains("deferred") && text_out.contains(&format!("→ {tomorrow}")),
        "expected /defer confirmation:\n{text_out}"
    );
    assert!(
        text_out.contains("↻ next:"),
        "expected recurring spawn output:\n{text_out}"
    );
    assert!(
        text_out.contains("undone") && text_out.contains("redone"),
        "expected /undo and /redo output:\n{text_out}"
    );
    assert!(
        text_out.contains("created template") && text_out.contains("standup.md"),
        "expected /template create & list:\n{text_out}"
    );
    assert!(
        text_out.contains(&format!("standup ({})", today.format("%Y-%m-%d")))
            && !text_out.contains("{{cursor}}"),
        "expected /template standup expansion:\n{text_out}"
    );
    assert!(
        text_out.contains("alias \"SER\" → [[SER Data Conversion Plan]]")
            && text_out.contains("aka: SER")
            && text_out.contains("Linked References (1)"),
        "expected alias + backlink resolution:\n{text_out}"
    );
    assert!(
        !text_out.contains("at oldest view")
            && !text_out.contains("at newest view")
            && !text_out.contains("error:"),
        "expected /back and /forward navigation without errors:\n{text_out}"
    );
    assert!(
        text_out.matches("zoom:").count() >= 2,
        "expected /forward to return to zoomed view:\n{text_out}"
    );

    // Verify persistent markdown state after /redo of recurring completion and /defer.
    let reloaded = Blink::with_home(root);
    let open_todos = reloaded
        .list_open_checkboxes(CheckboxListOptions::default())
        .unwrap();
    assert!(
        open_todos
            .iter()
            .any(|item| item.text.contains("Overdue yesterday task")
                && item
                    .text
                    .contains(&format!("[[{}]]", tomorrow.format("%Y-%m-%d")))),
        "expected deferred date in open todos: {open_todos:#?}"
    );
    assert!(
        open_todos.iter().any(|item| item.text.contains("Standup")),
        "expected spawned recurring next occurrence after /redo: {open_todos:#?}"
    );
}

#[test]
fn repl_home_command_switches_store_and_resets() {
    struct EnvRestore {
        xdg: Option<std::ffi::OsString>,
        blink_home: Option<std::ffi::OsString>,
    }
    impl Drop for EnvRestore {
        fn drop(&mut self) {
            match &self.xdg {
                Some(v) => std::env::set_var("XDG_CONFIG_HOME", v),
                None => std::env::remove_var("XDG_CONFIG_HOME"),
            }
            match &self.blink_home {
                Some(v) => std::env::set_var("BLINK_HOME", v),
                None => std::env::remove_var("BLINK_HOME"),
            }
        }
    }

    let _restore = EnvRestore {
        xdg: std::env::var_os("XDG_CONFIG_HOME"),
        blink_home: std::env::var_os("BLINK_HOME"),
    };

    let xdg_dir = tempfile::tempdir().unwrap();
    let initial_dir = tempfile::tempdir().unwrap();
    let custom_dir = tempfile::tempdir().unwrap();
    std::env::set_var("XDG_CONFIG_HOME", xdg_dir.path());
    std::env::remove_var("BLINK_HOME");

    let input = format!(
        "/home\n/home {}\ncaptured in custom repl home\n/home\n/home reset\n/quit\n",
        custom_dir.path().display()
    );
    let mut out = Vec::new();
    let init_root = initial_dir.path().to_path_buf();
    run_repl_with_io(Cursor::new(input.as_bytes()), &mut out, || {
        Blink::with_home(init_root)
    })
    .unwrap();

    let stdout = String::from_utf8(out).unwrap();
    assert!(stdout.contains("home:"), "{stdout}");
    assert!(stdout.contains("blink home set to"), "{stdout}");
    assert!(stdout.contains("(config)"), "{stdout}");
    assert!(stdout.contains("reset blink home"), "{stdout}");

    let hits = Blink::with_home(custom_dir.path().to_path_buf())
        .recall("custom repl home", RecallOptions::default())
        .unwrap();
    assert_eq!(hits.len(), 1);
}

#[test]
fn scoped_commands_list_matching_items_in_a_piped_repl() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let eng = Blink::with_home(root.clone());
    eng.capture_raw_for_date(
        chrono::NaiveDate::from_ymd_opt(2001, 1, 1).unwrap(),
        "- [ ] archivedscope priority #p2 ^0011223344556677",
    )
    .unwrap();
    eng.capture_raw("- [ ] unrelated task ^aabbccddeeff0000")
        .unwrap();
    eng.capture("reference https://example.com/scoped-link")
        .unwrap();
    eng.capture("scopednotes planning block").unwrap();
    eng.create_note("Scopednotes page", "", Vec::new(), Vec::new())
        .unwrap();

    let input = b"/tasks archivedscope\n/links scoped-link\n/notes scopednotes\n/quit\n";
    let mut out = Vec::new();
    run_repl_with_io(Cursor::new(input), &mut out, || Blink::with_home(root)).unwrap();
    let out = String::from_utf8(out).unwrap();
    assert!(out.contains("[1] [ ] archivedscope priority #p2"), "{out}");
    assert!(out.contains("https://example.com/scoped-link"), "{out}");
    assert!(out.contains("[[Scopednotes page]]"), "{out}");
    assert!(out.contains("scopednotes planning block"), "{out}");
    assert!(!out.contains("unrelated task"), "{out}");
    assert!(!out.contains("unknown command"), "{out}");
}

#[test]
fn done_by_docid_hash_index_zoom_unzoom_clear_and_bare_search_work() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let eng = Blink::with_home(root.clone());

    let prev_day = chrono::Local::now().date_naive() - chrono::Duration::days(1);
    let today = chrono::Local::now().date_naive();
    let sched = eng
        .capture_raw_for_date(
            prev_day,
            &format!(
                "- [ ] Scheduled cross-day item [[{}]] ^1122334455667788",
                today.format("%Y-%m-%d")
            ),
        )
        .unwrap();
    eng.capture_raw("- [ ] Second todo item ^9988776655443322")
        .unwrap();

    let input = format!(
        "/today\n/done #{}\n/todo\n/done #1\nParent zoom note\n/zoom\n/unzoom\n/clear\n/search\n/quit\n",
        sched.docid
    );
    let mut out = Vec::new();
    run_repl_with_io(Cursor::new(input.as_bytes()), &mut out, || {
        Blink::with_home(root.clone())
    })
    .unwrap();

    let text_out = String::from_utf8(out).unwrap();
    assert!(text_out.contains("Scheduled cross-day item"), "{text_out}");
    assert!(!text_out.contains("^1122334455667788"), "{text_out}");
    assert!(!text_out.contains("error: no match"), "{text_out}");
    assert!(text_out.contains("✓ Second todo item"), "{text_out}");
    assert!(text_out.contains("outdented"), "{text_out}");
    assert!(text_out.contains("usage: /search <query>"), "{text_out}");
    assert!(Blink::with_home(root)
        .list_all_open_checkboxes()
        .unwrap()
        .is_empty());
}

#[test]
fn future_meeting_prep_notes_recurring_and_nested_backlinks_work_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();

    let today = chrono::Local::now().date_naive();
    let tomorrow = today + chrono::Duration::days(1);
    let next_week_day = today + chrono::Duration::days(7);

    let input = concat!(
        "/meet [[Handler Component]] Product Requirements Discussion tomorrow 10:00\n",
        "Ask @X about Y\n",
        "/todo Confirm API deadline\n",
        "/end\n",
        "/meet [[Handler Component]] Product Requirements Discussion\n",
        "Check migration path\n",
        "/notes\n",
        "X confirmed Q2 target\n",
        "/end\n",
        "/meet [[Handler Component]] Product Requirements Discussion in 7 days 10:00\n",
        "Follow up on Q2 milestone\n",
        "/end\n",
        "/page Handler Component\n",
        "/quit\n"
    );

    let mut out = Vec::new();
    run_repl_with_io(Cursor::new(input.as_bytes()), &mut out, || {
        Blink::with_home(root.clone())
    })
    .unwrap();

    let text_out = String::from_utf8(out).unwrap();
    assert!(!text_out.contains("error:"), "{text_out}");
    assert!(
        text_out.contains("session: [[Handler Component]] Product Requirements Discussion · prep")
    );
    assert!(text_out.contains("Prep:"));
    assert!(text_out.contains("Ask @X about Y"));
    assert!(text_out.contains("Linked References (2)"), "{text_out}");
    assert!(text_out.contains("- Prep"), "{text_out}");
    assert!(text_out.contains("- Notes"), "{text_out}");
    assert!(text_out.contains("X confirmed Q2 target"), "{text_out}");

    let eng = Blink::with_home(root);
    let today_day = eng.open_day(today).unwrap();
    assert!(
        today_day.entries.is_empty(),
        "future meeting prep must not clutter today's file: {:?}",
        today_day.entries
    );

    let tmr_day = eng.open_day(tomorrow).unwrap();
    assert_eq!(
        tmr_day.entries.len(),
        1,
        "resuming should not duplicate block"
    );
    let tmr_body = &tmr_day.entries[0].body;
    assert!(tmr_body.contains("📝 [[Handler Component]] Product Requirements Discussion (10:00)"));
    assert!(
        !tmr_body.contains("[[[["),
        "must never double-wrap existing links: {tmr_body}"
    );
    assert!(tmr_body.contains("  - Prep\n    - Ask @X about Y"));
    assert!(tmr_body.contains("Confirm API deadline ^"));
    assert!(tmr_body.contains("Check migration path"));
    assert!(tmr_body.contains("  - Notes\n    - X confirmed Q2 target"));

    let next_day = eng.open_day(next_week_day).unwrap();
    assert_eq!(next_day.entries.len(), 1);
    assert!(next_day.entries[0]
        .body
        .contains("  - Prep\n    - Follow up on Q2 milestone"));
}

#[test]
fn trailing_meet_with_date_and_time_range_schedules_prep_on_target_day() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let today = chrono::Local::now().date_naive();
    let tomorrow = today.succ_opt().unwrap();

    let input = concat!(
        "Product Requirement Discussion tomorrow 10:00 \u{2013} 13:00 /meet\n",
        "Confirm scope\n",
        "/end\n",
        "/quit\n"
    );
    let mut out = Vec::new();
    run_repl_with_io(std::io::Cursor::new(input.as_bytes()), &mut out, || {
        Blink::with_home(root.to_path_buf())
    })
    .unwrap();

    let text_out = String::from_utf8(out).unwrap();
    assert!(!text_out.contains("error:"), "{text_out}");
    assert!(
        text_out
            .contains("session: Product Requirement Discussion · prep (Tomorrow · 10:00-13:00)"),
        "{text_out}"
    );

    let eng = Blink::with_home(root.to_path_buf());
    let today_day = eng.open_day(today).unwrap();
    assert!(
        today_day.entries.is_empty(),
        "trailing /meet must not capture into today's file: {:?}",
        today_day.entries
    );

    let tmr_day = eng.open_day(tomorrow).unwrap();
    assert_eq!(tmr_day.entries.len(), 1);
    let tmr_body = &tmr_day.entries[0].body;
    assert!(
        tmr_body.contains("- 📝 [[Product Requirement Discussion]] (10:00-13:00)"),
        "{tmr_body}"
    );
    assert!(
        tmr_body.contains("  - Prep\n    - Confirm scope"),
        "{tmr_body}"
    );
}

#[test]
fn carryover_task_ref_works_for_edit_get_delete_and_undo() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let today = chrono::Local::now().date_naive();
    let four_days_ago = today - chrono::Duration::days(4);
    let tomorrow_iso = today.succ_opt().unwrap().format("%Y-%m-%d").to_string();

    let eng = Blink::with_home(root.clone());
    let task_raw = blink::adapters::checkbox::create_checkbox_ref("- [ ] Original carryover task");
    let full_ref = blink::adapters::checkbox::extract_checkbox_ref(&task_raw).unwrap();
    let short_ref: String = full_ref.chars().take(6).collect();
    let rec = eng.capture_raw_for_date(four_days_ago, &task_raw).unwrap();
    drop(eng);

    let input1 = format!(
        "/edit {short_ref} Updated task tomorrow #p1\n/get {short_ref}\n/get #{short_ref}\n/edit #{short_ref} Second edit\n/edit decade\n/quit\n"
    );
    let mut out1 = Vec::new();
    run_repl_with_io(Cursor::new(input1.as_bytes()), &mut out1, || {
        Blink::with_home(root.clone())
    })
    .unwrap();
    let text1 = String::from_utf8(out1).unwrap();
    assert!(!text1.contains("no entry for"), "{text1}");
    assert!(
        text1.contains(&format!("Updated task [[{tomorrow_iso}]] #p1")),
        "{text1}"
    );
    assert!(
        text1.contains("interactive editor requires a terminal"),
        "{text1}"
    );

    let disk_after_edit = std::fs::read_to_string(&rec.filepath).unwrap();
    assert!(
        disk_after_edit.contains(&format!("- [ ] Second edit ^{full_ref}")),
        "{disk_after_edit}"
    );

    let input2 = format!("/delete {short_ref}\n/undo\n/quit\n");
    let mut out2 = Vec::new();
    run_repl_with_io(Cursor::new(input2.as_bytes()), &mut out2, || {
        Blink::with_home(root.clone())
    })
    .unwrap();
    let text2 = String::from_utf8(out2).unwrap();
    assert!(!text2.contains("error:"), "{text2}");
    assert!(text2.contains("\u{2713} deleted"), "{text2}");
    assert!(text2.contains("restored"), "{text2}");

    let disk_after_undo = std::fs::read_to_string(&rec.filepath).unwrap();
    assert!(
        disk_after_undo.contains(&format!("- [ ] Second edit ^{full_ref}")),
        "{disk_after_undo}"
    );
}

#[test]
fn today_command_expands_all_carryover_and_notebooks_dashboard_switches_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let eng = Blink::with_home(root.clone());

    let yesterday = chrono::Local::now().date_naive() - chrono::Duration::days(1);
    for i in 1..=12 {
        let task = blink::adapters::checkbox::create_checkbox_ref(&format!(
            "- [ ] Overdue task number {i:02}"
        ));
        eng.capture_raw_for_date(yesterday, &task).unwrap();
    }
    eng.capture("active notebook entry alpha").unwrap();
    drop(eng);

    let input = b"/today\n/today all\n/home\n/settings\n/nb work\nwork notebook entry beta\n/settings\n/nb active\n/quit\n";
    let mut out = Vec::new();
    run_repl_with_io(Cursor::new(input), &mut out, || {
        Blink::with_home(root.clone())
    })
    .unwrap();
    let text = String::from_utf8(out).unwrap();

    assert!(
        text.contains("(+2 more carryover \u{00b7} /today all or /tasks to browse)"),
        "{text}"
    );
    assert!(text.contains("Overdue task number 12"), "{text}");
    assert!(text.contains("nav: /zoom <n>"), "{text}");
    assert!(text.contains("notebook: active"), "{text}");
    assert!(
        text.contains("switched notebook") || text.contains("\u{2713} notebook: work"),
        "{text}"
    );
    assert!(
        text.contains("2 notebooks") || text.contains("* work"),
        "{text}"
    );

    let work_eng = Blink::with_home_and_notebook(root.clone(), Some("work")).unwrap();
    let work_hits = work_eng
        .recall("work notebook entry beta", RecallOptions::default())
        .unwrap();
    assert_eq!(work_hits.len(), 1);
    let active_hits = Blink::with_home(root.clone())
        .recall("work notebook entry beta", RecallOptions::default())
        .unwrap();
    assert!(active_hits.is_empty());

    // Re-running /today after completing [1] refreshes state.last_todos so /defer 1 today hits #02.
    let defer_input = b"/today\n/done 1\n/today\n/defer 1 today\n/quit\n";
    let mut defer_out = Vec::new();
    run_repl_with_io(Cursor::new(defer_input), &mut defer_out, || {
        Blink::with_home(root.clone())
    })
    .unwrap();
    let defer_text = String::from_utf8(defer_out).unwrap();
    assert!(
        defer_text.contains("deferred") || defer_text.contains("->"),
        "{defer_text}"
    );
    let today_iso = chrono::Local::now()
        .date_naive()
        .format("%Y-%m-%d")
        .to_string();
    let eng_after = Blink::with_home(root);
    let todos_after = eng_after
        .list_open_checkboxes(blink::engine::CheckboxListOptions::default())
        .unwrap();
    assert!(
        todos_after
            .iter()
            .any(|t| t.text.contains("Overdue task number 02") && t.text.contains(&today_iso)),
        "expected Overdue task 02 deferred to today after /done 1 + /today: {todos_after:#?}"
    );
}

#[test]
fn todo_done_without_arg_prints_usage_and_today_clears_stale_last_todos() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let eng = Blink::with_home(root.clone());
    eng.capture_raw("- [ ] active today task").unwrap();
    drop(eng);

    let input = b"/todo done\n/todo\n/today\n/done 1\n/quit\n";
    let mut out = Vec::new();
    run_repl_with_io(Cursor::new(input), &mut out, || {
        Blink::with_home(root.clone())
    })
    .unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(
        text.contains("usage: /todo done <text|#ref>"),
        "expected usage message for bare `/todo done`: {text}"
    );
    // `/today` with no carryover cleared `last_todos`, so `/done 1` must not complete the earlier `/todo` item.
    let eng_after = Blink::with_home(root);
    let open = eng_after
        .list_open_checkboxes(blink::engine::CheckboxListOptions::default())
        .unwrap();
    assert_eq!(open.len(), 1);
    assert!(open[0].text.contains("active today task"));
}
