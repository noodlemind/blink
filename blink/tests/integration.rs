use blink::engine::{Blink, CheckboxListOptions, RecallOptions};

fn temp_engine() -> (Blink, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let engine = Blink::with_home(dir.path().to_path_buf());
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
fn todo_capture_list_done_loop() {
    let (engine, _guard) = temp_engine();
    engine.capture_raw("- [ ] buy milk").unwrap();

    let open = engine
        .list_open_checkboxes(CheckboxListOptions::default())
        .unwrap();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].text, "buy milk");

    engine.complete_checkbox("buy milk").unwrap();

    let after = engine
        .list_open_checkboxes(CheckboxListOptions::default())
        .unwrap();
    assert!(after.is_empty());

    let content = std::fs::read_to_string(&open[0].path).unwrap();
    assert!(content.contains("- [x] buy milk"));
}

#[test]
fn todo_done_by_ref() {
    let (engine, _guard) = temp_engine();
    engine.capture_raw("- [ ] ship feature").unwrap();

    let open = engine
        .list_open_checkboxes(CheckboxListOptions::default())
        .unwrap();
    let ref_id = open[0].ref_id.clone();

    engine.complete_checkbox(&format!("#{ref_id}")).unwrap();

    let after = engine
        .list_open_checkboxes(CheckboxListOptions::default())
        .unwrap();
    assert!(after.is_empty());
}

#[test]
fn get_returns_indexed_body_without_context() {
    let (engine, _guard) = temp_engine();
    engine.capture("indexed body test").unwrap();
    engine.reindex().unwrap();

    let docid = engine
        .recall(
            "indexed",
            RecallOptions {
                limit: 1,
                ..Default::default()
            },
        )
        .unwrap()[0]
        .docid
        .clone();

    let result = engine.get(&docid, 0).unwrap();
    assert!(result.body.contains("indexed body test"));
    assert!(!result.body.contains("<!-- blink:entry -->"));
}

#[test]
fn external_extension_reports_missing_binary_clearly() {
    let err = blink::cli::ext::run_external("nonexistent_ext_xyz", &[]).unwrap_err();
    assert!(err.to_string().contains("not found"));
}
