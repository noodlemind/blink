use std::fs;

use blink_core::{
    CapturePort, CaptureRequest, DerivedIndex, FindPort, FindQuery, MarkdownSubstrate, ReadPort,
    ReadRequest,
};
use blink_index_sqlite::{SqliteFindAdapter, SqliteIndex};

fn setup() -> (MarkdownSubstrate, SqliteIndex, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let notebook = dir.path().join("notebooks").join("active");
    let substrate = MarkdownSubstrate::from_notebook_dir(notebook.clone());
    let index = SqliteIndex::new(notebook.join("index.sqlite"));
    (substrate, index, dir)
}

#[test]
fn rebuilds_cleanly_after_deleting_index_and_preserves_docid_parity() {
    let (sub, idx, _guard) = setup();
    let rec1 = sub
        .capture(&CaptureRequest::timestamped("kubernetes cluster migration"))
        .unwrap();
    let rec2 = sub
        .capture(&CaptureRequest::raw("- [ ] ship release artifacts"))
        .unwrap();

    // First search populates derived index via sync.
    let hits = idx.search(&sub, "kubernetes", 5).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].docid, rec1.docid);
    assert_eq!(
        sub.read(&ReadRequest::docid(&hits[0].docid, 0)).unwrap().docid,
        Some(rec1.docid.clone())
    );

    // Delete the SQLite DB completely and verify rebuild recovers everything from Markdown alone.
    fs::remove_file(idx.db_path()).unwrap();
    assert!(!idx.is_available());

    let rebuilt_count = idx.rebuild(&sub).unwrap();
    assert_eq!(rebuilt_count, 2);
    assert_eq!(idx.entry_count().unwrap(), 2);

    let hits_after = idx.search(&sub, "release", 5).unwrap();
    assert_eq!(hits_after.len(), 1);
    assert_eq!(hits_after[0].docid, rec2.docid);
}

#[test]
fn recovers_from_corrupt_sqlite_file() {
    let (sub, idx, _guard) = setup();
    sub.capture(&CaptureRequest::raw("corrupt recovery target"))
        .unwrap();

    fs::create_dir_all(idx.db_path().parent().unwrap()).unwrap();
    fs::write(idx.db_path(), b"not a valid sqlite database file").unwrap();

    let hits = idx.search(&sub, "recovery", 5).unwrap();
    assert_eq!(hits.len(), 1);
    assert!(hits[0].body.contains("corrupt recovery target"));
}

#[test]
fn syncs_external_markdown_edits_additions_and_deletions() {
    let (sub, idx, _guard) = setup();
    let rec = sub.capture(&CaptureRequest::raw("initial note")).unwrap();
    assert_eq!(idx.rebuild(&sub).unwrap(), 1);

    // External manual Markdown edit: add a new dated file and delete the original file.
    let manual_file = sub.paths().notebook_dir.join("2025-05-01.md");
    fs::write(
        &manual_file,
        "# 2025-05-01\n<!-- blink:entry -->\nexternally authored entry\n",
    )
    .unwrap();
    fs::remove_file(&rec.filepath).unwrap();

    let adapter = SqliteFindAdapter::new(&idx, &sub);
    let hits = adapter.find(&FindQuery::text("externally", 5)).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(idx.entry_count().unwrap(), 1);
    assert!(idx.search(&sub, "initial", 5).unwrap().is_empty());
}
