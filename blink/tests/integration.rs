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
