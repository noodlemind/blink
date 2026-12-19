#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::path::Path;

use blink::adapters::trail::TrailEventInput;
use blink::engine::{Blink, GraphDirection, GraphQueryOptions, RecallOptions, SupersedeRequest};
#[cfg(feature = "sqlite-index")]
use blink::engine::{CheckboxListOptions, DocEdge, GraphNode};
use blink_core::frontmatter::{PropOp, YamlValue};

fn build_rich_workspace() -> (tempfile::TempDir, Blink) {
    let dir = tempfile::tempdir().unwrap();
    let engine = Blink::with_home(dir.path().to_path_buf());

    engine
        .capture("Daily architecture sync for [[Plan Alpha]] #infra")
        .unwrap();
    engine
        .capture_raw("- [ ] Verify rollback drill !high")
        .unwrap();
    engine
        .capture_raw("- [x] Completed bootstrap step")
        .unwrap();

    let plan_a = engine
        .put_file(
            Path::new("plans/alpha.md"),
            "---\nid: plan/alpha\ntitle: Plan Alpha\nkind: plan\nstatus: draft\ntags:\n  - core\n  - auth\n---\n\nSee [[Spec Beta]] and [[Missing Ghost]].\n",
            None,
            true,
        )
        .unwrap();

    engine
        .put_file(
            Path::new("specs/beta.md"),
            "---\nid: spec/beta\ntitle: Spec Beta\nkind: spec\nstatus: active\nrelates_to: \"[[Plan Alpha]]\"\n---\n\nImplements verification for [[Learning Gamma]].\n",
            None,
            true,
        )
        .unwrap();

    engine
        .put_file(
            Path::new("learnings/gamma.md"),
            "---\nid: learn/gamma\ntitle: Learning Gamma\nkind: learning\nstatus: active\n---\n\nStandalone insight referencing [[Plan Alpha]] and [[Isolated Island]].\n",
            None,
            true,
        )
        .unwrap();

    engine
        .put_file(
            Path::new("notes/orphan.md"),
            "---\nid: note/orphan\ntitle: Orphan Note\nkind: note\nstatus: active\n---\n\nNo links in or out.\n",
            None,
            true,
        )
        .unwrap();

    engine
        .put_file(
            Path::new("notes/to-delete.md"),
            "---\nid: note/temp\ntitle: Temporary Note\nkind: note\nstatus: draft\n---\n\nTemporary scratch.\n",
            None,
            true,
        )
        .unwrap();

    engine
        .amend_file(
            "plans/alpha.md",
            plan_a.new_rev.as_deref().unwrap(),
            vec![PropOp::Set {
                key: "status".into(),
                value: YamlValue::String("active".into()),
            }],
            None,
        )
        .unwrap();

    // Create a note to supersede and one to retire.
    let legacy = engine
        .put_file(
            Path::new("plans/legacy.md"),
            "---\nid: plan/legacy\ntitle: Legacy Plan\nkind: plan\nstatus: active\n---\n\nOld plan body.\n",
            None,
            true,
        )
        .unwrap();
    engine
        .supersede_doc(SupersedeRequest {
            old_target: "plans/legacy.md".into(),
            expect_rev: legacy.new_rev.unwrap(),
            new_path: "plans/legacy-v2.md".into(),
            new_content: "---\nid: plan/legacy-v2\ntitle: Legacy Plan V2\nkind: plan\nstatus: active\n---\n\nReplacement referencing [[Plan Alpha]].\n".into(),
            update_old: true,
            op_id: Some("diff-sup-1".into()),
            reason: Some("upgrade".into()),
            actor: Some("diff-test".into()),
        })
        .unwrap();

    let retiring = engine
        .put_file(
            Path::new("learnings/stale.md"),
            "---\nid: learn/stale\ntitle: Stale Note\nkind: learning\nstatus: active\n---\n\nOld detail.\n",
            None,
            true,
        )
        .unwrap();
    engine
        .retire_doc(
            "learn/stale",
            retiring.new_rev.as_deref().unwrap(),
            Some("obsolete"),
            Some("diff-test"),
        )
        .unwrap();

    engine
        .append_trail(TrailEventInput {
            target: "plan/alpha".into(),
            op: "note".into(),
            actor: Some("diff-test".into()),
            prev_rev: None,
            new_rev: None,
            op_id: None,
            note: Some("verified".into()),
        })
        .unwrap();

    // External delete followed by delete refresh via doctor/sync
    std::fs::remove_file(dir.path().join("notebooks/active/notes/to-delete.md")).unwrap();

    (dir, engine)
}

#[cfg(feature = "sqlite-index")]
fn edge_tuple(e: &DocEdge) -> (String, u32, String, String, Option<String>) {
    (
        e.src_path.clone(),
        e.src_line,
        e.kind.clone(),
        e.dst.clone(),
        e.dst_path.clone(),
    )
}

#[cfg(feature = "sqlite-index")]
fn node_tuple(n: &GraphNode) -> (String, Option<String>, Option<String>, bool, u32, u32) {
    (
        n.id.clone(),
        n.rel_path.clone(),
        n.stable_id.clone(),
        n.resolved,
        n.in_degree,
        n.out_degree,
    )
}

#[cfg(feature = "sqlite-index")]
#[test]
fn diff_incremental_index_matches_full_rebuild_after_mutations_and_deletes() {
    let (dir, engine) = build_rich_workspace();

    let inc_all = engine.query_docs(None, &[], None, 100).unwrap();
    let inc_active = engine
        .query_docs(None, &[("status".into(), "active".into())], None, 100)
        .unwrap();
    let inc_plans = engine.query_docs(None, &[], Some("plans"), 100).unwrap();
    let inc_fts = engine
        .query_docs(Some("verification"), &[], None, 100)
        .unwrap();
    let inc_links = engine
        .doc_links_filtered("plans/alpha.md", 2, GraphDirection::Both, &[])
        .unwrap();
    let inc_graph = engine
        .doc_graph(&GraphQueryOptions {
            target: None,
            depth: 3,
            direction: GraphDirection::Both,
            kinds: Vec::new(),
            prefix: None,
            where_filters: Vec::new(),
            orphans: true,
            dangling: true,
            cycles: true,
            limit: 200,
        })
        .unwrap();
    let inc_path = engine
        .doc_path(
            "plans/alpha.md",
            "learnings/gamma.md",
            GraphDirection::Out,
            &[],
            5,
        )
        .unwrap();
    let inc_recall = engine
        .recall("architecture", RecallOptions::default())
        .unwrap();
    let inc_todos = engine
        .list_open_checkboxes(CheckboxListOptions::default())
        .unwrap();
    let inc_node = engine.open_node("Plan Alpha").unwrap();

    // Rebuild index completely from scratch on a fresh engine handle.
    let fresh = Blink::with_home(dir.path().to_path_buf());
    fresh.reindex().unwrap();

    let reb_all = fresh.query_docs(None, &[], None, 100).unwrap();
    let reb_active = fresh
        .query_docs(None, &[("status".into(), "active".into())], None, 100)
        .unwrap();
    let reb_plans = fresh.query_docs(None, &[], Some("plans"), 100).unwrap();
    let reb_fts = fresh
        .query_docs(Some("verification"), &[], None, 100)
        .unwrap();
    let reb_links = fresh
        .doc_links_filtered("plans/alpha.md", 2, GraphDirection::Both, &[])
        .unwrap();
    let reb_graph = fresh
        .doc_graph(&GraphQueryOptions {
            target: None,
            depth: 3,
            direction: GraphDirection::Both,
            kinds: Vec::new(),
            prefix: None,
            where_filters: Vec::new(),
            orphans: true,
            dangling: true,
            cycles: true,
            limit: 200,
        })
        .unwrap();
    let reb_path = fresh
        .doc_path(
            "plans/alpha.md",
            "learnings/gamma.md",
            GraphDirection::Out,
            &[],
            5,
        )
        .unwrap();
    let reb_recall = fresh
        .recall("architecture", RecallOptions::default())
        .unwrap();
    let reb_todos = fresh
        .list_open_checkboxes(CheckboxListOptions::default())
        .unwrap();
    let reb_node = fresh.open_node("Plan Alpha").unwrap();

    assert_eq!(
        inc_all
            .iter()
            .map(|d| (&d.rel_path, &d.rev))
            .collect::<Vec<_>>(),
        reb_all
            .iter()
            .map(|d| (&d.rel_path, &d.rev))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        inc_active
            .iter()
            .map(|d| &d.rel_path)
            .collect::<BTreeSet<_>>(),
        reb_active
            .iter()
            .map(|d| &d.rel_path)
            .collect::<BTreeSet<_>>()
    );
    assert_eq!(
        inc_plans
            .iter()
            .map(|d| &d.rel_path)
            .collect::<BTreeSet<_>>(),
        reb_plans
            .iter()
            .map(|d| &d.rel_path)
            .collect::<BTreeSet<_>>()
    );
    assert_eq!(
        inc_fts.iter().map(|d| &d.rel_path).collect::<Vec<_>>(),
        reb_fts.iter().map(|d| &d.rel_path).collect::<Vec<_>>()
    );
    assert_eq!(
        inc_links.iter().map(edge_tuple).collect::<Vec<_>>(),
        reb_links.iter().map(edge_tuple).collect::<Vec<_>>()
    );
    assert_eq!(
        inc_graph
            .nodes
            .iter()
            .map(node_tuple)
            .collect::<BTreeSet<_>>(),
        reb_graph
            .nodes
            .iter()
            .map(node_tuple)
            .collect::<BTreeSet<_>>()
    );
    assert_eq!(
        inc_graph
            .edges
            .iter()
            .map(edge_tuple)
            .collect::<BTreeSet<_>>(),
        reb_graph
            .edges
            .iter()
            .map(edge_tuple)
            .collect::<BTreeSet<_>>()
    );
    assert_eq!(inc_graph.cycles, reb_graph.cycles);
    assert_eq!(inc_path.found, reb_path.found);
    assert_eq!(inc_path.hops, reb_path.hops);
    assert_eq!(
        inc_recall.iter().map(|r| &r.docid).collect::<BTreeSet<_>>(),
        reb_recall.iter().map(|r| &r.docid).collect::<BTreeSet<_>>()
    );
    assert_eq!(
        inc_todos
            .iter()
            .map(|t| (&t.ref_id, &t.text))
            .collect::<Vec<_>>(),
        reb_todos
            .iter()
            .map(|t| (&t.ref_id, &t.text))
            .collect::<Vec<_>>()
    );
    assert_eq!(inc_node.linked.len(), reb_node.linked.len());

    let report = fresh.doctor_verify().unwrap();
    let verification = report.verification.unwrap();
    assert!(
        verification.ok,
        "doctor --verify failed: {:?}",
        verification.issues
    );
}

#[test]
fn diff_graph_retrieval_and_recall_match_canonical_invariants_across_features() {
    let (_dir, engine) = build_rich_workspace();

    // 1. Deleted file must never appear in queries regardless of backend.
    let all_docs = engine.query_docs(None, &[], None, 100).unwrap();
    let rels: BTreeSet<&str> = all_docs.iter().map(|d| d.rel_path.as_str()).collect();
    assert!(!rels.contains("notes/to-delete.md"));
    assert!(rels.contains("plans/alpha.md"));
    assert!(rels.contains("plans/legacy-v2.md"));
    assert!(rels.contains("learnings/stale.md"));

    // 2. Frontmatter filter + FTS filter parity.
    let active_plans = engine
        .query_docs(
            Some("replacement"),
            &[("status".into(), "active".into())],
            Some("plans"),
            20,
        )
        .unwrap();
    assert_eq!(active_plans.len(), 1);
    assert_eq!(active_plans[0].rel_path, "plans/legacy-v2.md");

    // 3. Full graph hygiene checks (orphans, dangling, 3-node cycle alpha->beta->gamma->alpha).
    let graph = engine
        .doc_graph(&GraphQueryOptions {
            target: None,
            depth: 3,
            direction: GraphDirection::Both,
            kinds: Vec::new(),
            prefix: None,
            where_filters: Vec::new(),
            orphans: true,
            dangling: true,
            cycles: true,
            limit: 200,
        })
        .unwrap();
    let orphan_rels: BTreeSet<&str> = graph
        .orphans
        .as_ref()
        .unwrap()
        .iter()
        .filter_map(|n| n.rel_path.as_deref())
        .collect();
    assert!(orphan_rels.contains("notes/orphan.md"));
    assert!(orphan_rels.contains("learnings/stale.md"));

    let dangling_dsts: BTreeSet<&str> = graph
        .dangling
        .as_ref()
        .unwrap()
        .iter()
        .map(|e| e.dst.as_str())
        .collect();
    assert!(dangling_dsts.contains("missing ghost"));
    assert!(dangling_dsts.contains("isolated island"));

    let cycles = graph.cycles.as_ref().unwrap();
    assert!(
        cycles.iter().any(|c| {
            c.contains(&"plans/alpha.md".to_string())
                && c.contains(&"specs/beta.md".to_string())
                && c.contains(&"learnings/gamma.md".to_string())
        }),
        "expected 3-node cycle in {cycles:?}"
    );

    // 4. Shortest path parity: alpha -> beta -> gamma = 2 hops.
    let path = engine
        .doc_path(
            "plans/alpha.md",
            "learnings/gamma.md",
            GraphDirection::Out,
            &[],
            5,
        )
        .unwrap();
    assert!(path.found);
    assert_eq!(path.hops, 2);

    // 5. Indexed recall vs no_index recall parity.
    let indexed = engine
        .recall("architecture", RecallOptions::default())
        .unwrap();
    let fallback = engine
        .recall(
            "architecture",
            RecallOptions {
                no_index: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        indexed.iter().map(|r| &r.docid).collect::<BTreeSet<_>>(),
        fallback.iter().map(|r| &r.docid).collect::<BTreeSet<_>>()
    );

    // 6. H1 title fallback, frontmatter-excluded FTS, diacritics folding, and normalized dangling edges.
    engine
        .put_file(
            Path::new("notes/202612100900-h1-only.md"),
            "---\nid: parity/cafe\nprovenance:\n  source: agent\nrelated: Missing Edge Target\n---\n\n# Heading Fallback\n\nEspresso and café notes.\n",
            None,
            true,
        )
        .unwrap();
    let h1_hits = engine.query_docs(Some("Heading"), &[], None, 10).unwrap();
    assert_eq!(h1_hits.len(), 1);
    assert_eq!(h1_hits[0].title, "Heading Fallback");

    // `agent` is under nested `provenance:` map (not body or fm_text), so FTS parity must return 0.
    assert!(
        engine
            .query_docs(Some("agent"), &[], None, 10)
            .unwrap()
            .is_empty(),
        "nested map values must not match body FTS"
    );
    // `cafe` matches `café` across both SQLite remove_diacritics 2 and fallback unicode61_tokens.
    assert_eq!(
        engine
            .query_docs(Some("cafe"), &[], None, 10)
            .unwrap()
            .len(),
        1
    );
    let edge_graph = engine
        .doc_graph(&GraphQueryOptions {
            dangling: true,
            ..Default::default()
        })
        .unwrap();
    assert!(edge_graph
        .dangling
        .as_ref()
        .unwrap()
        .iter()
        .any(|e| e.dst == "missing edge target"));

    // 7. doctor_verify invariants pass under both SQLite and --no-default-features.
    let report = engine.doctor_verify().unwrap();
    let ver = report.verification.unwrap();
    assert!(ver.ok, "unexpected verify issues: {:?}", ver.issues);

    // 8. Empty --where key parity, list_notebooks excludes ordinary subdirs, and Blink::get metadata parity.
    let all_docs = engine.query_docs(None, &[], None, 100).unwrap();
    let empty_where = engine
        .query_docs(None, &[("".into(), "ignored".into())], None, 100)
        .unwrap();
    assert_eq!(empty_where.len(), all_docs.len());

    let notebooks = engine.list_notebooks().unwrap();
    assert_eq!(notebooks.len(), 1);
    assert_eq!(notebooks[0].name, "active");

    let sample_hit = &engine
        .recall("architecture", RecallOptions::default())
        .unwrap()[0];
    let got = engine
        .get(&sample_hit.docid.to_ascii_uppercase(), 0)
        .unwrap();
    assert!(got.rel_path.is_some());
    assert!(got.rev.is_some());

    // 9. Uncreated virtual node unlinked references + #tag lines + 2-letter uppercase acronyms.
    engine.capture("#tooling discusses AI workflows").unwrap();
    let ai_view = engine.open_node("AI").unwrap();
    assert!(!ai_view.unlinked.is_empty());

    // 10. WAL supersede clean abort when new_path already exists keeps doctor_verify green.
    let alpha_doc = engine.get_doc("plans/alpha.md", false).unwrap();
    let conflict = engine.supersede_doc(SupersedeRequest {
        old_target: "plans/alpha.md".into(),
        expect_rev: alpha_doc.rev,
        new_path: "specs/beta.md".into(),
        new_content: "---\nid: conflict/1\ntitle: Conflict\n---\n\nBody.\n".into(),
        update_old: true,
        op_id: Some("diff-conflict-abort".into()),
        reason: None,
        actor: None,
    });
    assert!(conflict.is_err());
    let after_abort_ver = engine.doctor_verify().unwrap().verification.unwrap();
    assert!(
        after_abort_ver.ok,
        "doctor_verify failed after clean supersede abort: {:?}",
        after_abort_ver.issues
    );
}
