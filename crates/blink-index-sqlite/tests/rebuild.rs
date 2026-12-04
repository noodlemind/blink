use std::fs;

use blink_core::{
    CapturePort, CaptureRequest, DerivedIndex, FindPort, FindQuery, MarkdownSubstrate, MutatePort,
    Mutation, ReadPort, ReadRequest,
};
use blink_index_sqlite::{NodeKind, SqliteFindAdapter, SqliteIndex};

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

    let hits = idx.search(&sub, "kubernetes", 5).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].docid, rec1.docid);
    assert_eq!(
        sub.read(&ReadRequest::docid(&hits[0].docid, 0)).unwrap().docid,
        Some(rec1.docid.clone())
    );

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

    let manual_file = sub.paths().notebook_dir.join("2025-05-01.md");
    fs::write(
        &manual_file,
        "# 2025-05-01\n\n- externally authored entry\n",
    )
    .unwrap();
    fs::remove_file(&rec.filepath).unwrap();

    let adapter = SqliteFindAdapter::new(&idx, &sub);
    let hits = adapter.find(&FindQuery::text("externally", 5)).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(idx.entry_count().unwrap(), 1);
    assert!(idx.search(&sub, "initial", 5).unwrap().is_empty());
}

#[test]
fn graph_indexes_zettels_virtual_nodes_backlinks_with_context_and_unlinked_refs() {
    let (sub, idx, _guard) = setup();

    // Create a Zettel with an alias.
    let zettel = sub
        .mutate(&Mutation::CreateNote {
            title: "Thin Core Substrate".into(),
            body: "Keep core minimal.".into(),
            tags: vec!["architecture".into()],
            aliases: vec!["thin core".into()],
        })
        .unwrap();

    // Daily note with a nested linked reference, a virtual node, and an unlinked mention.
    sub.capture(&CaptureRequest::raw(
        "Reading [[How to Take Smart Notes]]\n  - connects directly to [[Thin Core Substrate]]\n    - child detail",
    ))
    .unwrap();
    sub.capture(&CaptureRequest::raw(
        "Need to keep a thin core substrate without bloat",
    ))
    .unwrap();
    sub.capture(&CaptureRequest::raw(
        "Ignore `thin core` in code and thin cores plural",
    ))
    .unwrap();

    let nodes = idx.list_nodes(&sub, "", 20).unwrap();
    assert!(nodes
        .iter()
        .any(|n| n.title == "Thin Core Substrate" && n.kind == NodeKind::Zettel && n.backlink_count == 1));
    assert!(nodes
        .iter()
        .any(|n| n.title == "How to Take Smart Notes" && n.kind == NodeKind::Virtual && n.backlink_count == 1));

    // Resolve by title, alias, and Zettel timestamp ID.
    let by_alias = idx.resolve_node(&sub, "thin core").unwrap().unwrap();
    assert_eq!(by_alias.path.as_ref(), Some(&zettel.path));
    let zettel_id = by_alias.zettel_id.clone().unwrap();
    let by_id = idx.resolve_node(&sub, &zettel_id).unwrap().unwrap();
    assert_eq!(by_id.title, "Thin Core Substrate");

    // Linked references capture parent breadcrumb + immediate children.
    let linked = idx
        .linked_references(&sub, "Thin Core Substrate", &by_alias.aliases)
        .unwrap();
    assert_eq!(linked.len(), 1);
    assert!(linked[0].parent_text.contains("How to Take Smart Notes"));
    assert_eq!(linked[0].child_lines, vec!["- child detail".to_string()]);

    // Unlinked references match whole-word phrases, skip already-linked & code spans.
    let unlinked = idx
        .unlinked_references(
            &sub,
            "Thin Core Substrate",
            &by_alias.aliases,
            Some(&zettel.path),
            10,
        )
        .unwrap();
    assert_eq!(unlinked.len(), 1);
    assert!(unlinked[0].line_text.contains("thin core substrate without bloat"));

    // Deleting index.sqlite and rebuilding reconstructs the exact graph from Markdown.
    fs::remove_file(idx.db_path()).unwrap();
    idx.rebuild(&sub).unwrap();
    let linked_after = idx
        .linked_references(&sub, "Thin Core Substrate", &by_alias.aliases)
        .unwrap();
    assert_eq!(linked_after.len(), 1);
}

#[test]
fn unified_tags_and_wikilinks_share_graph_nodes() {
    let (sub, idx, _guard) = setup();
    sub.capture(&CaptureRequest::raw("Tagged experiment #Testing"))
        .unwrap();
    sub.capture(&CaptureRequest::raw("Linked experiment [[Testing]]"))
        .unwrap();
    sub.mutate(&Mutation::CreateNote {
        title: "Architecture Specs".into(),
        body: "Core specs".into(),
        tags: vec!["Testing".into()],
        aliases: vec![],
    })
    .unwrap();

    let nodes = idx.list_nodes(&sub, "Testing", 10).unwrap();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].title, "Testing");
    assert_eq!(nodes[0].backlink_count, 3);

    let linked = idx.linked_references(&sub, "Testing", &[]).unwrap();
    assert_eq!(linked.len(), 3);
}

#[test]
fn partial_prefix_and_porter_stemmed_fts_queries_both_match() {
    let (sub, idx, _guard) = setup();
    sub.capture(&CaptureRequest::raw("Sync with @Michael on migration"))
        .unwrap();
    sub.capture(&CaptureRequest::raw("Testing tasks workflow"))
        .unwrap();

    let mich_hits = idx.search(&sub, "mich", 10).unwrap();
    assert_eq!(mich_hits.len(), 1);
    assert!(mich_hits[0].body.contains("@Michael"));

    let test_hits = idx.search(&sub, "testing", 10).unwrap();
    assert_eq!(test_hits.len(), 1);
    assert!(test_hits[0].body.contains("Testing tasks"));
}
