#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::fs;
use std::path::PathBuf;

use blink_core::markdown::{extract_links, parse_blocks, parse_entries, parse_frontmatter};
use blink_core::{
    CapturePort, CaptureRequest, CaptureTarget, CoreError, FindPort, FindQuery, LinkKind,
    MarkdownSubstrate, MutatePort, Mutation, ReadPort, ReadRequest,
};
use chrono::{Duration, Local};

fn temp_substrate() -> (MarkdownSubstrate, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let substrate = MarkdownSubstrate::from_notebook_dir(dir.path().to_path_buf());
    (substrate, dir)
}

#[test]
fn capture_pure_markdown_outliner_and_docid_parity() {
    let (sub, _guard) = temp_substrate();
    let rec1 = sub
        .capture(&CaptureRequest::timestamped(
            "first kernel note\n  - child insight",
        ))
        .unwrap();
    let rec2 = sub
        .capture(&CaptureRequest::raw("- [ ] raw checkbox line"))
        .unwrap();

    assert!(rec1.note_text.starts_with("- "));
    assert!(rec1
        .note_text
        .contains("first kernel note\n  - child insight"));
    assert_eq!(rec2.note_text, "- [ ] raw checkbox line");

    let content = fs::read_to_string(&rec1.filepath).unwrap();
    assert!(!content.contains("<!-- blink:entry -->"));

    let parsed = parse_entries(&content, &rec1.filepath);
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].docid, rec1.docid);
    assert_eq!(parsed[0].line_start, rec1.line_start);
    assert_eq!(parsed[0].line_end, rec1.line_end);
    assert_eq!(parsed[1].docid, rec2.docid);
    assert_eq!(parsed[1].line_start, rec2.line_start);
    assert_eq!(parsed[1].line_end, rec2.line_end);
}

#[test]
fn capture_under_block_nests_into_parent_subtree() {
    let (sub, _guard) = temp_substrate();
    let parent = sub.capture(&CaptureRequest::raw("- Parent topic")).unwrap();
    let sibling = sub
        .capture(&CaptureRequest::raw("- Sibling topic"))
        .unwrap();

    sub.capture(
        &CaptureRequest::raw("child one").with_target(CaptureTarget::UnderBlock {
            path: parent.filepath.clone(),
            parent_line: parent.line_start,
        }),
    )
    .unwrap();
    sub.capture(
        &CaptureRequest::raw("child two").with_target(CaptureTarget::UnderBlock {
            path: parent.filepath.clone(),
            parent_line: parent.line_start,
        }),
    )
    .unwrap();

    let content = fs::read_to_string(&parent.filepath).unwrap();
    let lines: Vec<&str> = content.lines().collect();
    let p_idx = lines.iter().position(|l| *l == "- Parent topic").unwrap();
    assert_eq!(lines[p_idx + 1], "  - child one");
    assert_eq!(lines[p_idx + 2], "  - child two");
    assert_eq!(lines[p_idx + 3], "- Sibling topic");
    assert!(sibling.docid != parent.docid);

    let blocks = parse_blocks(&content, &parent.filepath);
    assert_eq!(blocks.len(), 4);
    assert_eq!(blocks[1].parent_line, Some(parent.line_start));
    assert_eq!(blocks[1].depth, 1);
    assert_eq!(blocks[2].parent_line, Some(parent.line_start));
}

#[test]
fn create_note_creates_zettel_with_frontmatter_and_append_works() {
    let (sub, _guard) = temp_substrate();
    let receipt = sub
        .mutate(&Mutation::CreateNote {
            title: "Thin Core Substrate".into(),
            body: "Core owns only four ports.\nSee [[Derived Index]].".into(),
            tags: vec!["architecture".into()],
            aliases: vec!["thin core".into()],
        })
        .unwrap();

    let name = receipt.path.file_name().unwrap().to_str().unwrap();
    assert!(name.ends_with("-thin-core-substrate.md"));
    assert!(receipt.new_docid.is_some());

    let content = fs::read_to_string(&receipt.path).unwrap();
    let (fm, _) = parse_frontmatter(&content);
    assert_eq!(fm.title.as_deref(), Some("Thin Core Substrate"));
    assert_eq!(fm.aliases, vec!["thin core".to_string()]);
    assert_eq!(fm.tags, vec!["architecture".to_string()]);

    sub.capture(
        &CaptureRequest::raw("Additional reflection on [[Zettelkasten]].")
            .with_target(CaptureTarget::Note(receipt.path.clone())),
    )
    .unwrap();

    let updated = sub.read(&ReadRequest::file(&receipt.path)).unwrap();
    assert!(updated.body.contains("Additional reflection"));

    // Collision safety: creating another note with same title in same minute makes unique path.
    let second = sub
        .mutate(&Mutation::CreateNote {
            title: "Thin Core Substrate".into(),
            body: "Second copy".into(),
            tags: vec![],
            aliases: vec![],
        })
        .unwrap();
    assert_ne!(receipt.path, second.path);
}

#[test]
fn extract_links_parses_wikilinks_aliases_tags_and_skips_code() {
    let text = concat!(
        "- Connect [[Thin Core Substrate]] and [[Derived Index|Index]] #architecture #pkm/roam\n",
        "  - Ignore `[[Code Link]] #not_a_tag` and #4e8c1a\n",
        "```\n",
        "[[Fenced Link]] #fenced\n",
        "```\n",
    );
    let links = extract_links(text);
    assert_eq!(links.len(), 4);
    assert_eq!(links[0].target, "Thin Core Substrate");
    assert_eq!(links[0].kind, LinkKind::Wikilink);
    assert_eq!(links[1].target, "Derived Index");
    assert_eq!(links[1].display.as_deref(), Some("Index"));
    assert_eq!(links[2].target, "architecture");
    assert_eq!(links[2].kind, LinkKind::Tag);
    assert_eq!(links[3].target, "pkm/roam");
}

#[test]
fn capture_handles_missing_trailing_newline_and_stale_sidecar() {
    let (sub, _guard) = temp_substrate();
    fs::create_dir_all(&sub.paths().notebook_dir).unwrap();
    let today = Local::now().date_naive();
    let daily = sub.paths().daily_file_for(today);
    fs::write(&daily, "# manual\n- manual bullet without newline").unwrap();

    let rec = sub
        .capture(&CaptureRequest::raw("appended after manual"))
        .unwrap();
    let content = fs::read_to_string(&daily).unwrap();
    let parsed = parse_entries(&content, &daily);
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[1].docid, rec.docid);
    assert_eq!(parsed[1].line_start, rec.line_start);

    let sidecar = sub.paths().sidecar_path(&daily);
    assert!(sidecar.starts_with(sub.paths().cache_dir()));
    assert!(!sub.paths().notebook_dir.join(".blink.lock").exists());
    assert!(!blink_core::paths::legacy_sidecar_path(&daily).exists());
    fs::write(&sidecar, "1:1").unwrap();
    let rec2 = sub
        .capture(&CaptureRequest::raw("after stale sidecar"))
        .unwrap();
    let parsed2 = parse_entries(&fs::read_to_string(&daily).unwrap(), &daily);
    assert_eq!(parsed2[2].docid, rec2.docid);
}

#[test]
fn read_by_docid_line_range_and_path_traversal_guards() {
    let (sub, _guard) = temp_substrate();
    let r1 = sub.capture(&CaptureRequest::raw("alpha line")).unwrap();
    let r2 = sub
        .capture(&CaptureRequest::raw("beta parent\n  - beta child"))
        .unwrap();

    let res_plain = sub.read(&ReadRequest::docid(&r2.docid, 0)).unwrap();
    assert_eq!(res_plain.body, "- beta parent\n  - beta child");

    let res_hash = sub
        .read(&ReadRequest::docid(format!("#{}", r1.docid), 1))
        .unwrap();
    assert!(res_hash.body.contains("alpha line"));

    let range = sub
        .read(&ReadRequest::line_range(
            &r2.filepath,
            r2.line_start,
            r2.line_end,
            0,
        ))
        .unwrap();
    assert_eq!(range.body, "- beta parent\n  - beta child");

    let missing = sub.read(&ReadRequest::docid("deadbf", 0)).unwrap_err();
    assert!(matches!(missing, CoreError::NotFound(_)));

    let escape = sub
        .read(&ReadRequest::file(PathBuf::from("../outside.md")))
        .unwrap_err();
    assert!(matches!(escape, CoreError::InvalidInput(_)));
}

#[test]
fn list_files_orders_newest_first_and_filters_by_days() {
    let (sub, _guard) = temp_substrate();
    fs::create_dir_all(&sub.paths().notebook_dir).unwrap();
    let today = Local::now().date_naive();
    let old = today - Duration::days(20);
    let recent = today - Duration::days(2);

    fs::write(sub.paths().daily_file_for(old), "# old\n").unwrap();
    fs::write(sub.paths().daily_file_for(recent), "# recent\n").unwrap();
    fs::write(sub.paths().daily_file_for(today), "# today\n").unwrap();

    let all = sub.list_files(None).unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(all[0], sub.paths().daily_file_for(today));
    assert_eq!(all[1], sub.paths().daily_file_for(recent));
    assert_eq!(all[2], sub.paths().daily_file_for(old));

    let last_7 = sub.list_files(Some(7)).unwrap();
    assert_eq!(last_7.len(), 2);
    assert!(!last_7.contains(&sub.paths().daily_file_for(old)));
}

#[test]
fn find_text_and_recent_contracts() {
    let (sub, _guard) = temp_substrate();
    sub.capture(&CaptureRequest::raw("kubernetes deployment guide"))
        .unwrap();
    sub.capture(&CaptureRequest::raw("rust sports blog"))
        .unwrap();
    sub.capture(&CaptureRequest::raw("rust compiler performance"))
        .unwrap();

    assert!(sub.find(&FindQuery::text("   ", 10)).unwrap().is_empty());
    assert!(sub.find(&FindQuery::text("rust", 0)).unwrap().is_empty());

    let or_hits = sub
        .find(&FindQuery::text("kubernetes OR compiler", 10))
        .unwrap();
    assert_eq!(or_hits.len(), 2);

    let neg_hits = sub.find(&FindQuery::text("rust -sports", 10)).unwrap();
    assert_eq!(neg_hits.len(), 1);
    assert!(neg_hits[0].body.contains("compiler"));

    let recent = sub.find(&FindQuery::recent(7, 2)).unwrap();
    assert_eq!(recent.len(), 2);
    assert!(recent[0].body.contains("compiler"));
}

#[test]
fn mutate_replace_line_entry_and_delete_entry_cas() {
    let (sub, _guard) = temp_substrate();
    let rec1 = sub.capture(&CaptureRequest::raw("keep me")).unwrap();
    let rec2 = sub.capture(&CaptureRequest::raw("edit me")).unwrap();
    let rec3 = sub.capture(&CaptureRequest::raw("delete me")).unwrap();

    let crlf_file = sub.paths().notebook_dir.join("2025-01-01.md");
    fs::write(&crlf_file, "# 2025-01-01\r\n- hello\r\n").unwrap();
    sub.mutate(&Mutation::ReplaceLine {
        path: crlf_file.clone(),
        line: 2,
        expected: "- hello".into(),
        replacement: "- world".into(),
    })
    .unwrap();
    assert_eq!(
        fs::read_to_string(&crlf_file).unwrap(),
        "# 2025-01-01\r\n- world\r\n"
    );

    let receipt = sub
        .mutate(&Mutation::ReplaceEntry {
            docid: rec2.docid.clone(),
            expected_body: "- edit me".into(),
            new_body: "edited parent\n  - edited child".into(),
        })
        .unwrap();
    let new_docid = receipt.new_docid.expect("ReplaceEntry yields new_docid");
    assert_eq!(
        sub.read(&ReadRequest::docid(&new_docid, 0)).unwrap().body,
        "- edited parent\n  - edited child"
    );

    let del_target = sub
        .find(&FindQuery::text("delete me", 1))
        .unwrap()
        .remove(0);
    let del_receipt = sub
        .mutate(&Mutation::DeleteEntry {
            docid: del_target.docid.clone(),
            expected_body: "- delete me".into(),
        })
        .unwrap();
    assert_eq!(del_receipt.new_docid, None);
    assert!(matches!(
        sub.read(&ReadRequest::docid(&del_target.docid, 0)),
        Err(CoreError::NotFound(_))
    ));
    assert_eq!(
        sub.read(&ReadRequest::docid(&rec1.docid, 0)).unwrap().body,
        "- keep me"
    );
    assert!(rec3.docid != rec1.docid);
}

#[test]
fn skips_legacy_html_comment_lines_in_daily_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("2026-06-01.md");
    let content = concat!(
        "# 2026-06-01\n\n",
        "<!-- blink:entry -->\n",
        "- 09:00 First real note\n",
        "<!-- blink:entry -->\n",
        "Legacy unindented paragraph\n",
        "<!-- trailing comment -->\n",
    );

    let entries = parse_entries(content, &path);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].body, "- 09:00 First real note");
    assert_eq!(entries[1].body, "Legacy unindented paragraph");

    let blocks = parse_blocks(content, &path);
    assert_eq!(blocks.len(), 2);
    assert!(blocks.iter().all(|b| !b.text.contains("<!--")));
}

#[test]
fn date_target_mentions_and_multiline_url_nesting() {
    let (sub, _guard) = temp_substrate();
    let future = chrono::NaiveDate::from_ymd_opt(2099, 1, 15).unwrap();

    let rec = sub
        .capture(
            &CaptureRequest::timestamped(
                "Review SER Data Conversion Plan with @Sarah and @alex.chen.\nhttps://confluence/domain/page/entity",
            )
            .with_target(CaptureTarget::Date(future)),
        )
        .unwrap();
    assert!(rec.filepath.ends_with("2099-01-15.md"));
    let content = fs::read_to_string(&rec.filepath).unwrap();
    assert!(content.contains("\n  - https://confluence/domain/page/entity\n"));

    let links =
        extract_links("Ping @Sarah and @alex.chen. Ignore email alice@example.com and `@coded`");
    assert_eq!(links.len(), 2);
    assert_eq!(links[0].kind, LinkKind::Mention);
    assert_eq!(links[0].target, "Sarah");
    assert_eq!(links[1].kind, LinkKind::Mention);
    assert_eq!(links[1].target, "alex.chen");

    let bracketed = extract_links(
        "Review @[Michael Simpson] and @[[Michael Chen]] plus @Michael.Simpson under #[Data Conversion] and #[[SER Rollout]] without alice@example.com",
    );
    assert_eq!(bracketed.len(), 5);
    assert!(bracketed.iter().all(|l| l.kind != LinkKind::Wikilink));
    assert_eq!(bracketed[0].kind, LinkKind::Tag);
    assert_eq!(bracketed[0].target, "Data Conversion");
    assert_eq!(bracketed[1].kind, LinkKind::Tag);
    assert_eq!(bracketed[1].target, "SER Rollout");
    assert_eq!(bracketed[2].kind, LinkKind::Mention);
    assert_eq!(bracketed[2].target, "Michael Simpson");
    assert_eq!(bracketed[3].kind, LinkKind::Mention);
    assert_eq!(bracketed[3].target, "Michael Chen");
    assert_eq!(bracketed[4].kind, LinkKind::Mention);
    assert_eq!(bracketed[4].target, "Michael.Simpson");
}

#[test]
fn markdown_edge_cases_and_capture_with_pre_snapshot_contracts() {
    let (sub, _guard) = temp_substrate();

    // 1. Multi-backtick, single-line triple-backtick, tilde fences, and unclosed `[[a [[b]]`
    let link_text = concat!(
        "``a ` [[Skip Multi]] #skip1`` [[KeepOne]]\n",
        "```[[Skip Inline Triple]] #skip2``` [[KeepTwo]]\n",
        "~~~rust\n[[Skip Tilde]] #skip3\n```\n[[Still Inside Tilde]]\n~~~\n",
        "See [[unclosed [[KeepThree]] and #rawtag\n",
    );
    let links = extract_links(link_text);
    let targets: Vec<(&str, LinkKind)> =
        links.iter().map(|l| (l.target.as_str(), l.kind)).collect();
    assert_eq!(
        targets,
        vec![
            ("KeepOne", LinkKind::Wikilink),
            ("KeepTwo", LinkKind::Wikilink),
            ("KeepThree", LinkKind::Wikilink),
            ("rawtag", LinkKind::Tag),
        ]
    );

    // 2. Raw `#tag` capture is preserved as a bullet and parsed, while `# Heading` stays a heading.
    let tag_rec = sub.capture(&CaptureRequest::raw("#rust is great")).unwrap();
    assert_eq!(tag_rec.note_text, "- #rust is great");
    let loaded_tag = sub.read(&ReadRequest::docid(&tag_rec.docid, 0)).unwrap();
    assert_eq!(loaded_tag.body, "- #rust is great");

    // 3. Tab indentation works in parse_entries, parse_blocks, and UnderBlock.
    let tab_file = sub.paths().notebook_dir.join("2025-02-02.md");
    fs::create_dir_all(&sub.paths().notebook_dir).unwrap();
    fs::write(&tab_file, "# 2025-02-02\n- parent\n\t- tab child\n").unwrap();
    let tab_entries = parse_entries(&fs::read_to_string(&tab_file).unwrap(), &tab_file);
    assert_eq!(tab_entries.len(), 1);
    assert_eq!(tab_entries[0].body, "- parent\n\t- tab child");
    let tab_blocks = parse_blocks(&fs::read_to_string(&tab_file).unwrap(), &tab_file);
    assert_eq!(tab_blocks.len(), 2);
    assert_eq!(tab_blocks[1].depth, 1);

    // 4. capture_with_pre_snapshot returns None on brand-new daily file and Some(prev) on subsequent append.
    let future_date = chrono::NaiveDate::from_ymd_opt(2098, 5, 6).unwrap();
    let (pre1, rec1) = sub
        .capture_with_pre_snapshot(
            &CaptureRequest::raw("first entry").with_target(CaptureTarget::Date(future_date)),
        )
        .unwrap();
    assert_eq!(pre1, None);
    let expected_after_1 = fs::read_to_string(&rec1.filepath).unwrap();

    let (pre2, rec2) = sub
        .capture_with_pre_snapshot(
            &CaptureRequest::raw("second entry").with_target(CaptureTarget::Date(future_date)),
        )
        .unwrap();
    assert_eq!(pre2.as_deref(), Some(expected_after_1.as_str()));
    assert_ne!(rec1.docid, rec2.docid);

    // 5. ReadTarget with context = u32::MAX does not overflow.
    let max_ctx = sub
        .read(&ReadRequest::docid(&rec1.docid, u32::MAX))
        .unwrap();
    assert!(max_ctx.body.contains("first entry"));
    assert!(max_ctx.body.contains("second entry"));
}
