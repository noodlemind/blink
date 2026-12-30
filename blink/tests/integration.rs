#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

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
fn zettel_create_promote_and_link_unlinked_roundtrip() {
    let (engine, _guard) = temp_engine();
    let rec = engine
        .capture("Fleeting thought on Zettelkasten\n  - atomic notes compound over time")
        .unwrap();
    engine
        .capture("Unlinked mention of Atomic Notes here")
        .unwrap();

    let promoted = engine
        .promote_block(&rec.docid, Some("Atomic Notes"))
        .unwrap();
    assert!(promoted.note_path.exists());

    let view = engine.open_node("Atomic Notes").unwrap();
    assert_eq!(view.linked.len(), 1);
    assert_eq!(view.unlinked.len(), 1);

    engine
        .link_unlinked(&view.unlinked[0], &view.node.title)
        .unwrap();
    let after = engine.open_node("Atomic Notes").unwrap();
    assert_eq!(after.linked.len(), 2);
    assert!(after.unlinked.is_empty());
}

#[test]
fn external_extension_reports_missing_binary_clearly() {
    let err = blink::cli::ext::run_external("nonexistent_ext_xyz", &[]).unwrap_err();
    assert!(err.to_string().contains("not found"));
}

#[test]
fn hash_tag_recall_excludes_untagged_prose_and_unifies_nodes() {
    let (engine, _guard) = temp_engine();
    engine
        .capture("Just Testing the local script without a tag")
        .unwrap();
    engine.capture("Tracked item under #Testing").unwrap();
    engine.capture("Linked page reference [[Testing]]").unwrap();

    let nodes = engine.list_nodes("Testing", 10).unwrap();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].title, "Testing");

    let tag_hits = engine.recall("#Testing", RecallOptions::default()).unwrap();
    assert_eq!(tag_hits.len(), 2);
    assert!(tag_hits.iter().all(|h| !h.body.contains("local script")));
    assert!(tag_hits.iter().all(|h| !h.display.starts_with("- ")));

    let view = engine.open_node("Testing").unwrap();
    assert_eq!(view.linked.len(), 2);
    assert_eq!(view.unlinked.len(), 1);
    assert!(view.unlinked[0].line_text.contains("local script"));
}

#[test]
fn mentions_urls_and_future_day_scheduling_work_end_to_end() {
    let (engine, _guard) = temp_engine();
    let today = chrono::Local::now().date_naive();
    let tomorrow = today + chrono::Duration::days(1);

    let norm_cb = blink::adapters::checkbox::normalize_checkbox_capture(
        "[] Review SER Data Conversion Plan with @Sarah [[tomorrow]]\nhttps://confluence/domain/page/entity",
    )
    .unwrap();
    let cb_payload = blink::adapters::checkbox::create_checkbox_ref(&norm_cb);
    engine.capture_raw(&cb_payload).unwrap();

    engine
        .capture("Just Sarah chatting untagged without an at sign")
        .unwrap();
    engine
        .capture_for_date(tomorrow, "Standup reminder for tomorrow")
        .unwrap();

    // Open tasks include multiline [] task
    let open = engine
        .list_open_checkboxes(CheckboxListOptions::default())
        .unwrap();
    assert_eq!(open.len(), 1);
    assert!(open[0].text.contains("Review SER Data Conversion Plan"));

    // @Sarah resolves via unified graph and recall("@Sarah") excludes untagged prose
    let mention_hits = engine.recall("@Sarah", RecallOptions::default()).unwrap();
    assert_eq!(mention_hits.len(), 1);
    assert!(mention_hits[0].body.contains("@Sarah"));
    let sarah_view = engine.open_node("@Sarah").unwrap();
    assert_eq!(sarah_view.linked.len(), 1);
    assert_eq!(sarah_view.unlinked.len(), 1);

    // URL lookup via list_links & FTS5 search on URL
    let links = engine.list_links("confluence", 10).unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].url, "https://confluence/domain/page/entity");
    assert!(links[0].context.contains("Review SER Data Conversion Plan"));
    let fts_url = engine
        .recall(
            "https://confluence/domain/page/entity",
            RecallOptions::default(),
        )
        .unwrap();
    assert_eq!(fts_url.len(), 1);

    // open_day(tomorrow) shows both future daily entry AND expanded [[tomorrow]] scheduled backlink
    let day_view = engine.open_day(tomorrow).unwrap();
    assert_eq!(day_view.entries.len(), 1);
    assert!(day_view.entries[0].body.contains("Standup reminder"));
    assert_eq!(day_view.scheduled.len(), 1);
    assert!(day_view.scheduled[0]
        .line_text
        .contains("Review SER Data Conversion Plan"));

    // recent() does NOT get crowded by future-dated notes
    let recent = engine.recent(10, 7).unwrap();
    assert!(recent
        .iter()
        .all(|r| !r.body.contains("Standup reminder for tomorrow")));

    // Partial prefix search (e.g. /search mich) matches @Michael & stemmed queries match
    engine
        .capture("Follow up with @Michael on rollout")
        .unwrap();
    engine.capture("Testing tasks in progress").unwrap();
    let mich_hits = engine.recall("mich", RecallOptions::default()).unwrap();
    assert_eq!(mich_hits.len(), 1);
    assert!(mich_hits[0].body.contains("@Michael"));
    let stem_hits = engine.recall("testing", RecallOptions::default()).unwrap();
    assert_eq!(stem_hits.len(), 1);
    assert!(stem_hits[0].body.contains("Testing tasks"));

    // Two distinct Michaels with full names (@[Michael Simpson] and @[Michael Chen])
    engine
        .capture("Sync with @[Michael Simpson] on database cutover")
        .unwrap();
    engine
        .capture("Review with @[Michael Chen] on UI polish")
        .unwrap();

    let michaels = engine.list_nodes("Michael", 10).unwrap();
    assert!(michaels.iter().any(|n| n.title == "Michael Simpson"));
    assert!(michaels.iter().any(|n| n.title == "Michael Chen"));

    let simpson_hits = engine.recall("simpson", RecallOptions::default()).unwrap();
    assert_eq!(simpson_hits.len(), 1);
    assert!(simpson_hits[0].body.contains("Michael Simpson"));

    let exact_mention_hits = engine
        .recall("@[Michael Simpson]", RecallOptions::default())
        .unwrap();
    assert_eq!(exact_mention_hits.len(), 1);
    assert!(exact_mention_hits[0].body.contains("database cutover"));

    let simpson_view = engine.open_node("@[Michael Simpson]").unwrap();
    assert_eq!(simpson_view.linked.len(), 1);
    assert!(simpson_view.linked[0]
        .line_text
        .contains("database cutover"));
}

#[test]
fn no_index_capture_recall_and_recent_never_create_sqlite_db() {
    let (engine, _guard) = temp_engine();
    assert!(!engine.paths().index_db().exists());

    engine.capture("solo noindex token").unwrap();
    let hits = engine
        .recall(
            "noindex",
            RecallOptions {
                limit: 10,
                explain: false,
                no_index: true,
            },
        )
        .unwrap();
    assert_eq!(hits.len(), 1);

    let recent = engine.recent_no_index(10, 7).unwrap();
    assert_eq!(recent.len(), 1);
    assert!(recent[0].body.contains("solo noindex token"));
    assert!(!engine.paths().index_db().exists());
}

#[test]
fn cli_home_command_cli_flag_and_tilde_expansion() {
    use std::process::Command;

    let bin = env!("CARGO_BIN_EXE_blink");
    let fake_home = tempfile::tempdir().unwrap();
    let xdg_dir = tempfile::tempdir().unwrap();
    let custom_dir = tempfile::tempdir().unwrap();
    let override_dir = tempfile::tempdir().unwrap();

    // Persist a custom writable Blink home via `blink home <dir>`
    let set_out = Command::new(bin)
        .args(["home", &custom_dir.path().to_string_lossy()])
        .env("HOME", fake_home.path())
        .env("XDG_CONFIG_HOME", xdg_dir.path())
        .env_remove("BLINK_HOME")
        .output()
        .unwrap();
    assert!(
        set_out.status.success(),
        "set failed: {}",
        String::from_utf8_lossy(&set_out.stderr)
    );
    assert!(
        String::from_utf8_lossy(&set_out.stdout).contains("blink home set to"),
        "{}",
        String::from_utf8_lossy(&set_out.stdout)
    );

    // Capturing without BLINK_HOME writes into custom_dir
    let cap = Command::new(bin)
        .args(["++", "enterprise configured note"])
        .env("HOME", fake_home.path())
        .env("XDG_CONFIG_HOME", xdg_dir.path())
        .env_remove("BLINK_HOME")
        .output()
        .unwrap();
    assert!(cap.status.success());

    let found_in_custom = Blink::with_home(custom_dir.path().to_path_buf())
        .recall("enterprise configured", RecallOptions::default())
        .unwrap();
    assert_eq!(found_in_custom.len(), 1);

    // `--home <override>` beats saved config
    let cap_override = Command::new(bin)
        .args([
            "--home",
            &override_dir.path().to_string_lossy(),
            "++",
            "flag override note",
        ])
        .env("HOME", fake_home.path())
        .env("XDG_CONFIG_HOME", xdg_dir.path())
        .env_remove("BLINK_HOME")
        .output()
        .unwrap();
    assert!(cap_override.status.success());
    let found_in_override = Blink::with_home(override_dir.path().to_path_buf())
        .recall("flag override", RecallOptions::default())
        .unwrap();
    assert_eq!(found_in_override.len(), 1);

    // Tilde expansion works in BLINK_HOME (`~/sub-blink`)
    let cap_tilde = Command::new(bin)
        .args(["++", "tilde env note"])
        .env("HOME", fake_home.path())
        .env("XDG_CONFIG_HOME", xdg_dir.path())
        .env("BLINK_HOME", "~/sub-blink")
        .output()
        .unwrap();
    assert!(
        cap_tilde.status.success(),
        "{}",
        String::from_utf8_lossy(&cap_tilde.stderr)
    );
    let found_tilde = Blink::with_home(fake_home.path().join("sub-blink"))
        .recall("tilde env", RecallOptions::default())
        .unwrap();
    assert_eq!(found_tilde.len(), 1);

    // `blink home --reset` restores default `~/blink`
    let reset_out = Command::new(bin)
        .args(["home", "--reset"])
        .env("HOME", fake_home.path())
        .env("XDG_CONFIG_HOME", xdg_dir.path())
        .env_remove("BLINK_HOME")
        .output()
        .unwrap();
    assert!(reset_out.status.success());

    let show_json = Command::new(bin)
        .args(["home", "--json"])
        .env("HOME", fake_home.path())
        .env("XDG_CONFIG_HOME", xdg_dir.path())
        .env_remove("BLINK_HOME")
        .output()
        .unwrap();
    assert!(show_json.status.success());
    let show_str = String::from_utf8_lossy(&show_json.stdout);
    assert!(show_str.contains("\"source\": \"default\""), "{show_str}");
}

#[test]
fn notebook_stays_markdown_only_for_git_and_cloud_sync() {
    use std::fs;
    use std::path::Path;

    fn collect_non_git_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name == ".git" || name == ".gitignore" {
                continue;
            }
            if path.is_dir() {
                collect_non_git_files(&path, out);
            } else {
                out.push(path);
            }
        }
    }

    let (engine, _guard) = temp_engine();
    let notebook = &engine.paths().active_notebook;

    // Simulate a git repository initialized inside the active notebook.
    let git_dir = notebook.join(".git");
    fs::create_dir_all(&git_dir).unwrap();
    fs::write(git_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(git_dir.join("config"), "[core]\n\tbare = false\n").unwrap();
    fs::write(notebook.join(".gitignore"), "").unwrap();

    // Perform normal operations: daily captures, zettel creation, promote, edit, recall, reindex.
    let rec1 = engine.capture("cloud sync test note").unwrap();
    let rec2 = engine.capture_raw("- [ ] shared folder task").unwrap();
    engine
        .create_note("Shared Zettel", "Zettel body content", vec![], vec![])
        .unwrap();
    engine
        .promote_block(&rec1.docid, Some("Promoted Shared Note"))
        .unwrap();
    let loaded = engine.get(&rec2.docid, 0).unwrap();
    engine
        .mutate(&blink_core::Mutation::ReplaceEntry {
            docid: rec2.docid.clone(),
            expected_body: loaded.body,
            new_body: "- [ ] shared folder task updated".to_string(),
        })
        .unwrap();

    // Capture an old daily entry (> default 365 archive_after_days) so `doctor()` rotates it to archive/.
    let old_date = chrono::Local::now().date_naive() - chrono::Duration::days(400);
    engine
        .capture_for_date(old_date, "old entry to archive")
        .unwrap();

    engine.reindex().unwrap();
    let doctor_report = engine.doctor().unwrap();
    assert_eq!(doctor_report.archived_files, 1);

    let hits = engine
        .recall("shared folder task updated", RecallOptions::default())
        .unwrap();
    assert_eq!(hits.len(), 1);

    // Every file under active_notebook (excluding .git/.gitignore) must be plain .md.
    let mut notebook_files = Vec::new();
    collect_non_git_files(notebook, &mut notebook_files);
    assert!(
        !notebook_files.is_empty(),
        "expected markdown files in notebook"
    );
    for path in &notebook_files {
        assert_eq!(
            path.extension().and_then(|e| e.to_str()),
            Some("md"),
            "unexpected non-markdown file in shared notebook: {}",
            path.display()
        );
    }

    // Derived/lock files live under machine-local cache_dir, outside active_notebook.
    let cache_dir = engine.paths().cache_dir();
    let lock_path = engine.paths().notebook_paths().lock_file();
    let index_path = engine.paths().index_db();
    assert!(lock_path.starts_with(cache_dir));
    assert!(!lock_path.starts_with(notebook));
    assert!(lock_path.exists());
    assert!(index_path.starts_with(cache_dir));
    assert!(!index_path.starts_with(notebook));
    #[cfg(feature = "sqlite-index")]
    assert!(index_path.exists());

    // Simulate an external `git pull` / cloud sync modifying today's daily file on disk.
    let today = chrono::Local::now().date_naive();
    let daily_path = engine.paths().notebook_paths().daily_file_for(today);
    let mut disk_content = fs::read_to_string(&daily_path).unwrap();
    disk_content.push_str("- 12:00 synced from remote laptop");
    fs::write(&daily_path, disk_content).unwrap();

    // Subsequent recall and capture heal cleanly from the external edit.
    let synced_hits = engine
        .recall("synced from remote laptop", RecallOptions::default())
        .unwrap();
    assert_eq!(synced_hits.len(), 1);

    let after_sync = engine.capture("captured after remote sync").unwrap();
    let after_hits = engine
        .recall("captured after remote sync", RecallOptions::default())
        .unwrap();
    assert_eq!(after_hits.len(), 1);
    assert_eq!(after_hits[0].docid, after_sync.docid);
}

#[test]
fn multi_notebook_isolation_and_structured_doc_roundtrip() {
    use blink::adapters::config::save_registry;
    use blink_core::{PropOp, YamlValue};
    use std::collections::BTreeMap;
    use std::path::Path;

    let home = tempfile::tempdir().unwrap();
    let external_nb = tempfile::tempdir().unwrap();

    // Register an external notebook label in notebooks.json
    let mut reg = BTreeMap::new();
    reg.insert("team/core".to_string(), external_nb.path().to_path_buf());
    save_registry(&home.path().join("notebooks.json"), &reg).unwrap();

    let repo_a =
        Blink::with_home_and_notebook(home.path().to_path_buf(), Some("project/repo-a")).unwrap();
    let repo_b =
        Blink::with_home_and_notebook(home.path().to_path_buf(), Some("project/repo-b")).unwrap();
    let team = Blink::with_home_and_notebook(home.path().to_path_buf(), Some("team/core")).unwrap();

    assert_ne!(repo_a.paths().cache_dir(), repo_b.paths().cache_dir());
    assert_eq!(team.paths().active_notebook, external_nb.path());

    let put = repo_a
        .put_file(
            Path::new("learnings/cache/redis.md"),
            "---\nid: cache/redis\ntitle: \"Redis TTL\"\nkind: learning\ntags: [cache]\n---\n\nAlways set a jittered TTL.\n",
            None,
            true,
        )
        .unwrap();
    let rev1 = put.new_rev.unwrap();

    // Zero cross-notebook leakage
    assert!(repo_b
        .query_docs(Some("jittered"), &[], None, 10)
        .unwrap()
        .is_empty());

    // Amend with Obsidian-style list append + custom property
    repo_a
        .amend_file(
            "cache/redis",
            &rev1,
            vec![
                PropOp::AddToList {
                    key: "tags".into(),
                    values: vec![
                        YamlValue::String("cache".into()),
                        YamlValue::String("resilience".into()),
                    ],
                },
                PropOp::Set {
                    key: "status".into(),
                    value: YamlValue::String("active".into()),
                },
            ],
            None,
        )
        .unwrap();

    let doc = repo_a.get_doc("cache/redis", true).unwrap();
    assert_eq!(doc.rel_path, "learnings/cache/redis.md");
    assert_eq!(doc.frontmatter["status"], "active");
    assert_eq!(
        doc.frontmatter["tags"],
        serde_json::json!(["cache", "resilience"])
    );

    let queried = repo_a
        .query_docs(
            Some("jittered"),
            &[
                ("kind".into(), "learning".into()),
                ("tags".into(), "resilience".into()),
            ],
            Some("learnings/"),
            10,
        )
        .unwrap();
    assert_eq!(queried.len(), 1);
    assert_eq!(queried[0].stable_id.as_deref(), Some("cache/redis"));

    let notebooks = repo_a.list_notebooks().unwrap();
    assert!(notebooks
        .iter()
        .any(|n| n.name == "project/repo-a" && n.active));
    assert!(notebooks
        .iter()
        .any(|n| n.name == "team/core" && n.registered));
}

#[test]
fn non_tty_recall_never_silently_captures_and_cli_flags_behave_cleanly() {
    use std::process::{Command, Stdio};

    let home = tempfile::tempdir().unwrap();
    let bin = env!("CARGO_BIN_EXE_blink");

    // 1. `blink search nonexistent </dev/null` must NOT capture and must leave store empty.
    let search_out = Command::new(bin)
        .args(["search", "nonexistent"])
        .env("BLINK_HOME", home.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(search_out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&search_out.stdout).trim(),
        "no matches"
    );

    // 2. `blink +idea </dev/null` (`+idea` is a search, not `+ idea`) must NOT capture either.
    let plus_out = Command::new(bin)
        .args(["+idea"])
        .env("BLINK_HOME", home.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(plus_out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&plus_out.stdout).trim(),
        "no matches"
    );

    let active_dir = home.path().join("notebooks").join("active");
    if active_dir.exists() {
        let md_files: Vec<_> = std::fs::read_dir(&active_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("md"))
            .collect();
        assert!(
            md_files.is_empty(),
            "non-tty recall mutated vault: {md_files:?}"
        );
    }

    // 3. Invalid typed flags fail in non-JSON mode with exit code 2 (E_USAGE).
    let bad_days = Command::new(bin)
        .args(["todo", "--days", "abc"])
        .env("BLINK_HOME", home.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(bad_days.status.code(), Some(2));

    let bad_port = Command::new(bin)
        .args(["web", "--port", "abc"])
        .env("BLINK_HOME", home.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(bad_port.status.code(), Some(2));

    let bad_limit = Command::new(bin)
        .args(["todo", "--limit", "0"])
        .env("BLINK_HOME", home.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(bad_limit.status.code(), Some(2));

    // 4. `blink home --reset --json` succeeds cleanly.
    let home_reset = Command::new(bin)
        .args(["home", "--reset", "--json"])
        .env("BLINK_HOME", home.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(home_reset.status.code(), Some(0));
    let reset_json: serde_json::Value = serde_json::from_slice(&home_reset.stdout).unwrap();
    assert_eq!(reset_json["reset"], true);

    // 5. `blink search --where` / `--prefix` with empty bare query and `blink get --context 2 #id`.
    let eng = Blink::with_home(home.path().to_path_buf());
    eng.put_file(
        std::path::Path::new("plans/p1.md"),
        "---\nid: plan/1\ntitle: Plan One\nstatus: active\n---\n\nbody\n",
        None,
        true,
    )
    .unwrap();
    let note = eng.capture("first line\nsecond line\nthird line").unwrap();

    let where_search = Command::new(bin)
        .args(["search", "--where", "status=active", "--json"])
        .env("BLINK_HOME", home.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(where_search.status.code(), Some(0));
    let where_json: serde_json::Value = serde_json::from_slice(&where_search.stdout).unwrap();
    assert_eq!(where_json["data"]["results"].as_array().unwrap().len(), 1);

    let get_ctx = Command::new(bin)
        .args([
            "get",
            "--context",
            "2",
            &format!("#{}", note.docid),
            "--json",
        ])
        .env("BLINK_HOME", home.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(get_ctx.status.code(), Some(0));
    let get_json: serde_json::Value = serde_json::from_slice(&get_ctx.stdout).unwrap();
    assert_eq!(get_json["docid"], note.docid);
}

#[test]
fn note_search_finds_all_words_in_any_order_indexed_or_not() {
    let home = tempfile::tempdir().unwrap();
    let engine = Blink::with_home(home.path().to_path_buf());
    engine
        .capture("decided to use postgres over dynamo for billing")
        .unwrap();
    engine.capture("billing invoice for Dana").unwrap();

    for no_index in [false, true] {
        let find = |query: &str| {
            engine
                .recall(
                    query,
                    RecallOptions {
                        no_index,
                        ..Default::default()
                    },
                )
                .unwrap()
                .len()
        };
        assert_eq!(find("postgres billing"), 1, "no_index={no_index}");
        assert_eq!(find("billing postgres"), 1, "no_index={no_index}");
        assert_eq!(find("billing & postgres"), 1, "no_index={no_index}");
        assert_eq!(find("postgres over"), 1, "no_index={no_index}");
        assert_eq!(find("billing"), 2, "no_index={no_index}");
        assert_eq!(find("postgres invoice"), 0, "no_index={no_index}");
        assert_eq!(find("\"over postgres\""), 0, "no_index={no_index}");
        assert_eq!(find("\"postgres over\""), 1, "no_index={no_index}");
        assert_eq!(find("\"postgres\""), 1, "no_index={no_index}");
        assert_eq!(find("\"postgres ov\""), 0, "no_index={no_index}");
        assert_eq!(find("\"use OR postgres\""), 0, "no_index={no_index}");
        assert_eq!(find("\"dynamo\" OR \"invoice\""), 2, "no_index={no_index}");
    }
}

#[test]
fn words_side_by_side_rank_first_indexed_or_not() {
    let home = tempfile::tempdir().unwrap();
    let engine = Blink::with_home(home.path().to_path_buf());
    engine.capture("postgres billing moves friday").unwrap();
    engine.capture("billing before the postgres move").unwrap();
    for no_index in [false, true] {
        let options = RecallOptions {
            limit: 1,
            no_index,
            ..Default::default()
        };
        let hits = engine.recall("postgres billing", options).unwrap();
        assert_eq!(hits.len(), 1);
        assert!(
            hits[0].body.contains("postgres billing"),
            "no_index={no_index}: {}",
            hits[0].body
        );
    }
}

#[test]
fn a_long_note_with_the_phrase_ranks_above_a_short_one_without() {
    let home = tempfile::tempdir().unwrap();
    let engine = Blink::with_home(home.path().to_path_buf());
    let padding = "padding ".repeat(2000);
    for (path, title, body) in [
        (
            "notes/long.md",
            "overview",
            format!("postgres billing {padding}"),
        ),
        (
            "notes/short.md",
            "billing postgres",
            "then billing before postgres".into(),
        ),
    ] {
        let content = format!("---\ntitle: {title}\n---\n\n# {title}\n\n{body}\n");
        std::fs::create_dir_all(home.path().join("notebooks/active/notes")).unwrap();
        std::fs::write(home.path().join("notebooks/active").join(path), content).unwrap();
    }
    let docs = engine
        .query_docs(Some("postgres billing"), &[], None, 1)
        .unwrap();
    assert_eq!(docs[0].rel_path, "notes/long.md");
    for no_index in [false, true] {
        let options = RecallOptions {
            limit: 1,
            no_index,
            ..Default::default()
        };
        let hits = engine.recall("postgres billing", options).unwrap();
        assert!(
            hits[0].path.ends_with("long.md"),
            "no_index={no_index}: {}",
            hits[0].path
        );
    }
}

#[test]
fn misspelled_search_suggests_words_that_find_something() {
    let home = tempfile::tempdir().unwrap();
    let engine = Blink::with_home(home.path().to_path_buf());
    engine
        .capture("database choice: postgres over dynamo")
        .unwrap();

    assert_eq!(engine.suggest_query("databse").as_deref(), Some("database"));
    assert_eq!(
        engine.suggest_query("postgers databse").as_deref(),
        Some("postgres database")
    );
    assert_eq!(engine.suggest_query("database"), None);
    assert_eq!(engine.suggest_query("zebra"), None);
}

#[test]
fn task_priorities_are_not_listed_as_pages() {
    let home = tempfile::tempdir().unwrap();
    let engine = Blink::with_home(home.path().to_path_buf());
    engine
        .capture_raw("- [ ] review the plan #p1 #work")
        .unwrap();
    let titles = |engine: &Blink| -> Vec<String> {
        let nodes = engine.list_nodes("", 20).unwrap();
        nodes.into_iter().map(|n| n.title).collect()
    };
    assert_eq!(titles(&engine), ["work"]);
    assert!(engine.list_nodes("p1", 20).unwrap().is_empty());
    assert_eq!(
        engine
            .recall("#p1", RecallOptions::default())
            .unwrap()
            .len(),
        1
    );

    engine.capture("see [[p1]] for the launch").unwrap();
    assert!(titles(&engine).contains(&"p1".to_string()));
}
