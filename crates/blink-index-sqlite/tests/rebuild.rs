#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::fs;
use std::time::Duration;

use blink_core::markdown::compute_docid;
use blink_core::{
    CapturePort, CaptureRequest, CaptureTarget, DerivedIndex, FindPort, FindQuery,
    MarkdownSubstrate, MutatePort, Mutation, ReadPort, ReadRequest,
};
use blink_index_sqlite::{NodeKind, SqliteFindAdapter, SqliteIndex, SCHEMA_VERSION};
use chrono::NaiveDate;

fn setup() -> (MarkdownSubstrate, SqliteIndex, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let notebook = dir.path().join("notebooks").join("active");
    let substrate = MarkdownSubstrate::from_notebook_dir(notebook);
    let index = SqliteIndex::new(substrate.paths().cache_dir().join("index.sqlite"));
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
        sub.read(&ReadRequest::docid(&hits[0].docid, 0))
            .unwrap()
            .docid,
        Some(rec1.docid.clone())
    );

    idx.remove_db_files();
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
    assert!(nodes.iter().any(|n| n.title == "Thin Core Substrate"
        && n.kind == NodeKind::Zettel
        && n.backlink_count == 1));
    assert!(nodes.iter().any(|n| n.title == "How to Take Smart Notes"
        && n.kind == NodeKind::Virtual
        && n.backlink_count == 1));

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
    assert!(unlinked[0]
        .line_text
        .contains("thin core substrate without bloat"));

    // Deleting index.sqlite and rebuilding reconstructs the exact graph from Markdown.
    idx.remove_db_files();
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

#[test]
fn indexes_tasks_with_priorities_refs_due_dates_and_filtering() {
    let (sub, idx, _guard) = setup();
    let today = chrono::Local::now().date_naive();
    let old_date = today - chrono::Duration::days(60);

    let today_file = sub
        .paths()
        .notebook_dir
        .join(format!("{}.md", today.format("%Y-%m-%d")));
    fs::create_dir_all(sub.paths().notebook_dir.as_path()).unwrap();
    fs::write(
        &today_file,
        concat!(
            "# Today\n\n",
            "- [ ] Ship release #p1 [[2026-12-20]] ^A1B2C3D4E5F60718\n",
            "  * [X] Verify checksums #P2\n",
            "+ [ ] Empty-next should be kept\n",
            "- [ ]   \n",
            "```\n",
            "- [ ] Task inside code fence #p1\n",
            "```\n",
            "- [ ] Not a priority #p10 #p4\n",
        ),
    )
    .unwrap();

    let old_file = sub
        .paths()
        .notebook_dir
        .join(format!("{}.md", old_date.format("%Y-%m-%d")));
    fs::write(&old_file, "# Old\n\n- [ ] Ancient open task\n").unwrap();

    sub.mutate(&Mutation::CreateNote {
        title: "Roadmap".into(),
        body: "- [ ] Zettel task #p3 [[2026-12-25]]".into(),
        tags: vec![],
        aliases: vec![],
    })
    .unwrap();

    let open_recent = idx.list_tasks(&sub, false, Some(14)).unwrap();
    assert_eq!(open_recent.len(), 4);
    assert!(open_recent
        .iter()
        .all(|t| !t.text.contains("code fence") && !t.text.contains("Ancient")));

    let ship = open_recent
        .iter()
        .find(|t| t.text.starts_with("Ship release"))
        .unwrap();
    assert_eq!(ship.priority, Some(1));
    assert_eq!(ship.ref_id, "a1b2c3d4e5f60718");
    assert!(!ship.text.contains('^'));
    assert_eq!(ship.due_date.as_deref(), Some("2026-12-20"));
    assert_eq!(
        ship.file_date.as_deref(),
        Some(today.format("%Y-%m-%d").to_string().as_str())
    );

    let zettel_task = open_recent
        .iter()
        .find(|t| t.text.starts_with("Zettel task"))
        .unwrap();
    assert_eq!(zettel_task.priority, Some(3));
    assert_eq!(zettel_task.file_date, None);
    assert_eq!(zettel_task.due_date.as_deref(), Some("2026-12-25"));
    assert_eq!(
        zettel_task.ref_id,
        compute_docid(&zettel_task.path, zettel_task.line, "")
    );

    let no_prio = open_recent
        .iter()
        .find(|t| t.text.starts_with("Not a priority"))
        .unwrap();
    assert_eq!(no_prio.priority, None);

    let all_tasks = idx.list_tasks(&sub, true, None).unwrap();
    assert_eq!(all_tasks.len(), 6);
    assert!(all_tasks
        .iter()
        .any(|t| t.done && t.text == "Verify checksums #P2" && t.priority == Some(2)));
    assert!(all_tasks
        .iter()
        .any(|t| !t.done && t.text == "Ancient open task"));

    // Incremental single-file update removes deleted/completed tasks cleanly.
    fs::remove_file(&old_file).unwrap();
    let after_delete = idx.list_tasks(&sub, true, None).unwrap();
    assert_eq!(after_delete.len(), 5);
    assert!(!after_delete.iter().any(|t| t.text == "Ancient open task"));
}

#[test]
fn indexes_meetings_with_prep_notes_times_and_ended_flags() {
    let (sub, idx, _guard) = setup();
    let d1 = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
    let d2 = NaiveDate::from_ymd_opt(2026, 12, 9).unwrap();

    sub.capture(
        &CaptureRequest::raw(
            "- 📝 [[Product Requirements]] (10:00-10:30)\n  - Prep\n    - Review RFC\n    - Confirm SLA\n  - Notes\n    - Agreed on v7 schema",
        )
        .with_target(CaptureTarget::Date(d1)),
    )
    .unwrap();

    sub.capture(
        &CaptureRequest::raw("- 09:30 [ ] 📝 Standup (09:30)\n  - Notes\n    - On track")
            .with_target(CaptureTarget::Date(d2)),
    )
    .unwrap();

    sub.capture(&CaptureRequest::raw("- 📝 Retro (ended)").with_target(CaptureTarget::Date(d1)))
        .unwrap();

    // Non-daily Zettel note with a 📝 bullet must not be indexed as a meeting.
    sub.mutate(&Mutation::CreateNote {
        title: "Meeting Template".into(),
        body: "- 📝 Not a daily meeting".into(),
        tags: vec![],
        aliases: vec![],
    })
    .unwrap();

    let meetings = idx.list_meetings(&sub).unwrap();
    assert_eq!(meetings.len(), 3);

    let standup = meetings.iter().find(|m| m.title == "Standup").unwrap();
    assert_eq!(standup.date, "2026-12-09");
    assert_eq!(standup.time_label.as_deref(), Some("09:30"));
    assert!(!standup.ended);
    assert_eq!(standup.prep_count, 0);
    assert_eq!(standup.notes_count, 1);
    assert!(standup.notes_line.is_some());

    let prd = meetings
        .iter()
        .find(|m| m.title == "Product Requirements")
        .unwrap();
    assert_eq!(prd.raw_title, "[[Product Requirements]]");
    assert_eq!(prd.norm_title, "product requirements");
    assert_eq!(prd.time_label.as_deref(), Some("10:00-10:30"));
    assert!(prd.ended);
    assert!(prd.prep_line.is_some());
    assert!(prd.notes_line.is_some());
    assert_eq!(prd.prep_count, 2);
    assert_eq!(prd.notes_count, 1);

    let retro = meetings.iter().find(|m| m.title == "Retro").unwrap();
    assert!(retro.ended);
    assert_eq!(retro.time_label, None);
}

#[test]
fn indexes_urls_with_balanced_parens_code_skipping_dedup_and_context() {
    let (sub, idx, _guard) = setup();
    let d1 = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();

    sub.capture(
        &CaptureRequest::raw(
            concat!(
                "- [ ] Read [Rust Wiki](https://en.wikipedia.org/wiki/Rust_(programming_language)) ^a1b2c3d4e5f60718\n",
                "  - See (https://en.wikipedia.org/wiki/Foo_(bar)). and `https://ignored.example.com`\n",
                "  - Duplicate in same entry https://en.wikipedia.org/wiki/Foo_(bar)\n",
                "  - Parent context test\n",
                "    - https://bare-child.example.org/docs\n",
                "  - ```\n",
                "    https://fenced.example.org/skip\n",
                "    ```",
            ),
        )
        .with_target(CaptureTarget::Date(d1)),
    )
    .unwrap();

    let all_urls = idx.list_urls(&sub, "", 20).unwrap();
    assert_eq!(all_urls.len(), 3);
    assert!(!all_urls
        .iter()
        .any(|u| u.url.contains("ignored") || u.url.contains("fenced")));

    let wiki = all_urls
        .iter()
        .find(|u| u.url == "https://en.wikipedia.org/wiki/Rust_(programming_language)")
        .unwrap();
    assert_eq!(wiki.label.as_deref(), Some("Rust Wiki"));
    assert!(!wiki.context.contains('^'));
    assert!(!wiki.context.contains("https://"));
    assert!(wiki.context.contains("Rust Wiki"));

    assert!(all_urls
        .iter()
        .any(|u| u.url == "https://en.wikipedia.org/wiki/Foo_(bar)" && u.label.is_none()));

    let bare_child = all_urls
        .iter()
        .find(|u| u.url == "https://bare-child.example.org/docs")
        .unwrap();
    assert_eq!(bare_child.context, "Parent context test");

    let filtered = idx.list_urls(&sub, "parent bare-child", 10).unwrap();
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].url, "https://bare-child.example.org/docs");
}

#[test]
fn open_node_bundle_recall_linked_and_resolve_node_precedence() {
    let (sub, idx, _guard) = setup();

    // Create Zettel with alias "arch".
    let zettel = sub
        .mutate(&Mutation::CreateNote {
            title: "System Architecture".into(),
            body: "Core design.".into(),
            tags: vec![],
            aliases: vec!["arch".into()],
        })
        .unwrap();

    // Daily note linking to both [[arch]] (creates virtual node "arch" if unchecked, but alias must win!)
    // and [[System Architecture]], plus an unlinked mention.
    sub.capture(&CaptureRequest::raw(
        "Discussed [[arch]] and [[System Architecture]] and [[Arch Linux]]",
    ))
    .unwrap();
    sub.capture(&CaptureRequest::raw(
        "Need a clean system architecture review soon",
    ))
    .unwrap();

    // Precedence: alias on real Zettel beats Virtual node with exact norm_key "arch".
    let resolved_alias = idx.resolve_node(&sub, "arch").unwrap().unwrap();
    assert_eq!(resolved_alias.title, "System Architecture");
    assert_eq!(resolved_alias.kind, NodeKind::Zettel);

    // Virtual node resolves when no real page or alias matches.
    let resolved_virtual = idx.resolve_node(&sub, "Arch Linux").unwrap().unwrap();
    assert_eq!(resolved_virtual.kind, NodeKind::Virtual);

    // Filename stem resolves as lowest precedence.
    let stem = zettel.path.file_stem().unwrap().to_str().unwrap();
    let resolved_stem = idx.resolve_node(&sub, stem).unwrap().unwrap();
    assert_eq!(resolved_stem.title, "System Architecture");

    // open_node_bundle returns node, linked, and unlinked in a single sync.
    let (node, linked, unlinked) = idx.open_node_bundle(&sub, "arch", 10).unwrap();
    assert_eq!(node.unwrap().title, "System Architecture");
    assert_eq!(linked.len(), 1);
    assert_eq!(unlinked.len(), 1);
    assert!(unlinked[0].line_text.contains("system architecture review"));

    let (missing, m_linked, m_unlinked) =
        idx.open_node_bundle(&sub, "Nonexistent Node", 10).unwrap();
    assert!(missing.is_none());
    assert!(m_linked.is_empty());
    assert!(m_unlinked.is_empty());

    // recall_linked_for_query handles exact node and partial multi-node dedup.
    let exact_recall = idx.recall_linked_for_query(&sub, "arch", 10).unwrap();
    assert_eq!(exact_recall.len(), 1);

    let partial_recall = idx.recall_linked_for_query(&sub, "ar", 10).unwrap();
    assert_eq!(partial_recall.len(), 1);
}

#[test]
fn persistent_connection_sync_ttl_invalidate_and_external_delete_recovery() {
    let (sub, idx, _guard) = setup();
    let rec = sub
        .capture(&CaptureRequest::raw("alpha initial note"))
        .unwrap();

    // Default TTL is ZERO: external edits are detected immediately.
    assert_eq!(idx.search(&sub, "alpha", 5).unwrap().len(), 1);

    // Enable TTL caching.
    idx.set_sync_ttl(Duration::from_secs(60));
    assert_eq!(idx.search(&sub, "alpha", 5).unwrap().len(), 1);

    // Write a new file while within TTL: cached connection skips stat/walk.
    let extra = sub.paths().notebook_dir.join("2026-12-01.md");
    fs::write(&extra, "# 2026-12-01\n\n- beta cached bypass\n").unwrap();
    assert!(idx.search(&sub, "beta", 5).unwrap().is_empty());

    // invalidate_sync forces next query to pick up the external edit.
    idx.invalidate_sync();
    assert_eq!(idx.search(&sub, "beta", 5).unwrap().len(), 1);

    // Deleting the DB file externally while cached Store is open triggers clean rebuild.
    #[cfg(unix)]
    fs::remove_file(idx.db_path()).unwrap();
    #[cfg(not(unix))]
    idx.remove_db_files();
    assert_eq!(idx.search(&sub, "alpha", 5).unwrap().len(), 1);
    assert_eq!(idx.search(&sub, "beta", 5).unwrap().len(), 1);

    // Rebuild after cached connection works cleanly.
    let rebuilt = idx.rebuild(&sub).unwrap();
    assert_eq!(rebuilt, 2);

    // Removing original markdown file is detected after invalidate_sync.
    fs::remove_file(&rec.filepath).unwrap();
    idx.invalidate_sync();
    assert!(idx.search(&sub, "alpha", 5).unwrap().is_empty());
    assert_eq!(idx.entry_count().unwrap(), 1);
}

#[test]
fn migrates_legacy_v6_database_to_v7_cleanly() {
    let (sub, idx, _guard) = setup();
    sub.capture(&CaptureRequest::raw("- [ ] Migrate me #p1"))
        .unwrap();

    fs::create_dir_all(idx.db_path().parent().unwrap()).unwrap();
    {
        let conn = rusqlite::Connection::open(idx.db_path()).unwrap();
        conn.execute_batch(
            "CREATE TABLE documents (id INTEGER PRIMARY KEY, docid TEXT);
             PRAGMA user_version = 6;",
        )
        .unwrap();
    }

    let tasks = idx.list_tasks(&sub, false, None).unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].text, "Migrate me #p1");
    assert_eq!(tasks[0].priority, Some(1));

    let conn = rusqlite::Connection::open(idx.db_path()).unwrap();
    let version: i32 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, SCHEMA_VERSION);
    assert_eq!(SCHEMA_VERSION, 9);
}

#[test]
fn schema_v9_indexes_arbitrary_frontmatter_filters_edges_and_supersedes() {
    use std::path::PathBuf;

    let (sub, idx, _guard) = setup();
    sub.mutate(&Mutation::PutFile {
        path: PathBuf::from("learnings/auth/jwt-v1.md"),
        content: concat!(
            "---\n",
            "id: auth/jwt-v1\n",
            "title: \"JWT Rotation v1\"\n",
            "kind: learning\n",
            "status: active\n",
            "priority: 1\n",
            "tags: [auth, security]\n",
            "project: \"[[Auth Service]]\"\n",
            "---\n\n",
            "Rotate JWT signing keys weekly.\n"
        )
        .into(),
        expect_rev: None,
        create_only: true,
    })
    .unwrap();

    sub.mutate(&Mutation::PutFile {
        path: PathBuf::from("learnings/auth/jwt-v2.md"),
        content: concat!(
            "---\n",
            "id: auth/jwt-v2\n",
            "title: \"JWT Rotation v2\"\n",
            "kind: learning\n",
            "status: active\n",
            "priority: 2\n",
            "tags: [auth, zero-trust]\n",
            "supersedes: auth/jwt-v1\n",
            "---\n\n",
            "Rotate JWT_SIGNING_KEY every 24h.\n"
        )
        .into(),
        expect_rev: None,
        create_only: true,
    })
    .unwrap();

    sub.mutate(&Mutation::PutFile {
        path: PathBuf::from("plans/auth-service.md"),
        content: concat!(
            "---\n",
            "id: plan/auth-service\n",
            "title: \"Auth Service\"\n",
            "kind: plan\n",
            "status: draft\n",
            "---\n\n",
            "See [[JWT Rotation v2]].\n"
        )
        .into(),
        expect_rev: None,
        create_only: true,
    })
    .unwrap();

    idx.rebuild(&sub).unwrap();

    assert_eq!(
        idx.resolve_stable_id(&sub, "auth/jwt-v1")
            .unwrap()
            .map(|p| sub.paths().rel_path(&p).unwrap()),
        Some("learnings/auth/jwt-v1.md".to_string())
    );

    let hits = idx
        .query_files(
            &sub,
            Some("JWT_SIGNING_KEY"),
            &[
                ("kind".into(), "learning".into()),
                ("tags".into(), "zero-trust".into()),
                ("priority".into(), "2".into()),
            ],
            Some("learnings/"),
            10,
        )
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].rel_path, "learnings/auth/jwt-v2.md");

    let superseding = idx.superseded_by(&sub, "learnings/auth/jwt-v1.md").unwrap();
    assert_eq!(superseding, vec!["learnings/auth/jwt-v2.md".to_string()]);

    let edges = idx.file_edges(&sub, "auth/jwt-v1", 2).unwrap();
    assert!(edges
        .iter()
        .any(|e| e.kind == "fm:supersedes" && e.src_path == "learnings/auth/jwt-v2.md"));
    assert!(edges
        .iter()
        .any(|e| e.kind == "fm:project" && e.dst_path.as_deref() == Some("plans/auth-service.md")));
}

#[test]
fn hardening_prefix_boundary_case_insensitive_supersedes_delete_cleanup_and_trigger_repair() {
    let (sub, idx, _guard) = setup();

    sub.mutate(&Mutation::PutFile {
        path: std::path::PathBuf::from("learnings/a.md"),
        content: "---\nid: learn/a\ntitle: \"Alpha Concept\"\nkind: learning\n---\n\nbody a\n"
            .into(),
        expect_rev: None,
        create_only: true,
    })
    .unwrap();
    sub.mutate(&Mutation::PutFile {
        path: std::path::PathBuf::from("learnings-other/b.md"),
        content: "---\nid: learn/b\ntitle: \"Beta Other\"\nkind: learning\nSupersedes: \"Alpha Concept\"\n---\n\nbody b\n"
            .into(),
        expect_rev: None,
        create_only: true,
    })
    .unwrap();

    idx.rebuild(&sub).unwrap();

    // --prefix learnings must not match learnings-other/b.md
    let scoped = idx
        .query_files(&sub, None, &[], Some("learnings"), 10)
        .unwrap();
    assert_eq!(scoped.len(), 1);
    assert_eq!(scoped[0].rel_path, "learnings/a.md");

    // Case-insensitive `Supersedes` key + title scalar resolves back to `learnings-other/b.md`
    let sup = idx.superseded_by(&sub, "learn/a").unwrap();
    assert_eq!(sup, vec!["learnings-other/b.md".to_string()]);

    // Removing target updates dst_path to NULL on refresh_file
    let a_full = sub.paths().notebook_dir.join("learnings/a.md");
    fs::remove_file(&a_full).unwrap();
    idx.refresh_file(&sub, &a_full).unwrap();
    let edges_after_del = idx.file_edges(&sub, "learn/b", 1).unwrap();
    assert!(edges_after_del
        .iter()
        .all(|e| e.dst_path.as_deref() != Some("learnings/a.md")));

    // Dropping FTS triggers externally repairs cleanly on next open
    {
        let conn = rusqlite::Connection::open(idx.db_path()).unwrap();
        conn.execute("DROP TRIGGER IF EXISTS files_ai", []).unwrap();
    }
    let idx_reopened = SqliteIndex::new(idx.db_path().to_path_buf());
    let hits = idx_reopened
        .query_files(&sub, Some("Beta"), &[], None, 10)
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].rel_path, "learnings-other/b.md");

    // Simulated interrupted rebuild: populated files/documents/indexed_files with user_version=0 and empty files_fts
    {
        let conn = rusqlite::Connection::open(idx_reopened.db_path()).unwrap();
        conn.execute_batch(
            "DROP TRIGGER IF EXISTS files_ai;
             DROP TRIGGER IF EXISTS documents_ai;
             DELETE FROM files_fts;
             DELETE FROM documents_fts;
             PRAGMA user_version = 0;",
        )
        .unwrap();
    }
    let idx_recovered = SqliteIndex::new(idx_reopened.db_path().to_path_buf());
    let recovered_hits = idx_recovered
        .query_files(&sub, Some("Beta"), &[], None, 10)
        .unwrap();
    assert_eq!(recovered_hits.len(), 1);
    assert_eq!(recovered_hits[0].rel_path, "learnings-other/b.md");
}

#[test]
fn filtered_edge_traversal_and_graph_snapshot_work() {
    use blink_index_sqlite::EdgeDirection;

    let (sub, idx, _guard) = setup();
    sub.mutate(&Mutation::PutFile {
        path: std::path::PathBuf::from("notes/plan.md"),
        content: "---\nid: p/1\ntitle: \"Plan 1\"\nkind: plan\n---\n\nSee [[Target Doc]] #ops\n"
            .into(),
        expect_rev: None,
        create_only: true,
    })
    .unwrap();
    sub.mutate(&Mutation::PutFile {
        path: std::path::PathBuf::from("notes/target.md"),
        content: "---\nid: d/1\ntitle: \"Target Doc\"\nsupersedes: p/1\n---\n\nbody\n".into(),
        expect_rev: None,
        create_only: true,
    })
    .unwrap();
    idx.rebuild(&sub).unwrap();

    // Outgoing from plan.md sees wikilink + tag (2 edges), incoming sees fm:supersedes from target.md (1 edge)
    let out_all = idx
        .file_edges_filtered(&sub, "p/1", 1, EdgeDirection::Out, &[])
        .unwrap();
    assert_eq!(out_all.len(), 2);

    let out_wiki = idx
        .file_edges_filtered(&sub, "p/1", 1, EdgeDirection::Out, &["wikilink".into()])
        .unwrap();
    assert_eq!(out_wiki.len(), 1);
    assert_eq!(out_wiki[0].dst_path.as_deref(), Some("notes/target.md"));

    let in_fm = idx
        .file_edges_filtered(&sub, "p/1", 1, EdgeDirection::In, &["fm:*".into()])
        .unwrap();
    assert_eq!(in_fm.len(), 1);
    assert_eq!(in_fm[0].src_path, "notes/target.md");
    assert_eq!(in_fm[0].kind, "fm:supersedes");

    let snap = idx.load_graph_snapshot(&sub).unwrap();
    assert_eq!(snap.nodes.len(), 2);
    assert_eq!(snap.edges.len(), 3);
}

#[test]
fn incremental_sync_recreates_virtual_nodes_resolves_aliases_and_non_zettels() {
    let (sub, idx, _guard) = setup();

    // Daily note links to [[Topic]] and [[AliasTopic]] and [[Plain Guide]]
    sub.capture(&CaptureRequest::raw(
        "Ref [[Topic]] and [[AliasTopic]] and [[Plain Guide]]",
    ))
    .unwrap();
    // Unlinked mention for an uncreated virtual node
    sub.capture(&CaptureRequest::raw("Mentioning Uncreated Concept here"))
        .unwrap();

    // Non-Zettel .md file outside notes/ with no frontmatter
    let guide = sub.paths().notebook_dir.join("guides/plain.md");
    fs::create_dir_all(guide.parent().unwrap()).unwrap();
    fs::write(&guide, "# Plain Guide\n\nPlain body.\n").unwrap();

    // Create two Zettels sharing title "Topic" (plus an alias on the second)
    let z1 = sub
        .mutate(&Mutation::PutFile {
            path: std::path::PathBuf::from("notes/topic-1.md"),
            content: "---\nid: t/1\ntitle: \"Topic\"\n---\n\nFirst.\n".into(),
            expect_rev: None,
            create_only: true,
        })
        .unwrap();
    let z2 = sub
        .mutate(&Mutation::PutFile {
            path: std::path::PathBuf::from("notes/topic-2.md"),
            content: "---\nid: t/2\ntitle: \"Topic\"\naliases: [AliasTopic]\n---\n\nSecond.\n"
                .into(),
            expect_rev: None,
            create_only: true,
        })
        .unwrap();

    // Sync resolves alias + non-zettel dst_path and finds unlinked refs on uncreated virtual nodes
    let snap = idx.load_graph_snapshot(&sub).unwrap();
    assert!(snap
        .edges
        .iter()
        .any(|e| e.dst == "aliastopic" && e.dst_path.as_deref() == Some("notes/topic-2.md")));
    assert!(snap
        .edges
        .iter()
        .any(|e| e.dst == "plain guide" && e.dst_path.as_deref() == Some("guides/plain.md")));

    let (virt_node, _, virt_unlinked) = idx.open_node_bundle(&sub, "Uncreated Concept", 5).unwrap();
    assert!(virt_node.is_none());
    assert_eq!(virt_unlinked.len(), 1);

    // Delete second Zettel -> title-collision fallback restores first Zettel in `nodes`
    fs::remove_file(&z2.path).unwrap();
    let resolved_after_del2 = idx.resolve_node(&sub, "Topic").unwrap().unwrap();
    assert_eq!(resolved_after_del2.kind, NodeKind::Zettel);
    assert_eq!(resolved_after_del2.path.as_ref(), Some(&z1.path));

    // Delete first Zettel -> virtual node "topic" is recreated because daily note still links to it
    fs::remove_file(&z1.path).unwrap();
    let resolved_virtual = idx.resolve_node(&sub, "Topic").unwrap().unwrap();
    assert_eq!(resolved_virtual.kind, NodeKind::Virtual);
    assert_eq!(resolved_virtual.backlink_count, 1);

    // Case-insensitive docid lookup returns full file metadata
    let hits = idx.search(&sub, "Mentioning", 5).unwrap();
    let upper = hits[0].docid.to_ascii_uppercase();
    let (hit, rel, _, rev) = idx.get_by_docid_with_meta(&sub, &upper).unwrap().unwrap();
    assert_eq!(hit.docid, hits[0].docid);
    assert!(!rel.is_empty());
    assert_eq!(rev.len(), 64);

    // stable_id precedence over another doc's title when resolving edges
    sub.mutate(&Mutation::PutFile {
        path: std::path::PathBuf::from("docs/a.md"),
        content: "---\nid: doc/a\ntitle: \"ABC\"\n---\n\nTitle collision.\n".into(),
        expect_rev: None,
        create_only: true,
    })
    .unwrap();
    sub.mutate(&Mutation::PutFile {
        path: std::path::PathBuf::from("docs/b.md"),
        content: "---\nid: ABC\ntitle: \"Target B\"\n---\n\nReal ABC.\n".into(),
        expect_rev: None,
        create_only: true,
    })
    .unwrap();
    sub.mutate(&Mutation::PutFile {
        path: std::path::PathBuf::from("docs/c.md"),
        content: "---\nid: doc/c\ntitle: \"Doc C\"\nsupersedes: ABC\n---\n\nBody.\n".into(),
        expect_rev: None,
        create_only: true,
    })
    .unwrap();
    let snap2 = idx.load_graph_snapshot(&sub).unwrap();
    assert!(snap2.edges.iter().any(|e| {
        e.src_path == "docs/c.md" && e.dst == "abc" && e.dst_path.as_deref() == Some("docs/b.md")
    }));
}
