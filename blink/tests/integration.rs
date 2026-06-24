use std::env;

use blink::engine::{Blink, RecallOptions};

fn temp_engine() -> (Blink, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    env::set_var("BLINK_HOME", dir.path());
    let engine = Blink::new();
    (engine, dir)
}

#[test]
fn capture_and_recall() {
    let (engine, _guard) = temp_engine();
    engine.capture("kubernetes deployment").unwrap();
    engine.capture("lunch at cafe").unwrap();

    let results = engine
        .recall(
            "kubernetes",
            RecallOptions {
                limit: 5,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(!results.is_empty());
    assert!(results[0].display.to_lowercase().contains("kubernetes"));
}

#[test]
fn reindex_from_markdown() {
    let (engine, _guard) = temp_engine();
    engine.capture("standup notes").unwrap();
    let total = engine.reindex().unwrap();
    assert!(total >= 1);

    let results = engine
        .recall(
            "standup",
            RecallOptions {
                limit: 5,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(!results.is_empty());
}

#[test]
fn engine_facade_roundtrip() {
    let (engine, _guard) = temp_engine();
    let note = engine.capture("engine facade test").unwrap();
    assert!(!note.note_text.is_empty());
    assert!(note.filepath.exists());
}
