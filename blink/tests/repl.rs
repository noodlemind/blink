use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};

use blink::cli::repl::run_repl_with_io;
use blink::engine::{Blink, RecallOptions};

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
    let hits = eng
        .recall("kubernetes", RecallOptions::default())
        .unwrap();
    // Both lines were captured (not diverted to recall on the second line).
    assert_eq!(hits.len(), 2);

    let slash_hits = eng
        .recall("literal", RecallOptions::default())
        .unwrap();
    assert_eq!(slash_hits.len(), 1);
    assert!(slash_hits[0].body.contains("/literal slash note"));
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

    // Seed a crashed meeting recovery file; startup must NOT run recovery before prompt.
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
