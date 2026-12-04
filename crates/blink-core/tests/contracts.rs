use std::fs;
use std::path::PathBuf;

use blink_core::markdown::parse_entries;
use blink_core::{
    CapturePort, CaptureRequest, CoreError, FindPort, FindQuery, MarkdownSubstrate, MutatePort,
    Mutation, ReadPort, ReadRequest, ENTRY_DELIMITER,
};
use chrono::{Duration, Local};

fn temp_substrate() -> (MarkdownSubstrate, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let substrate = MarkdownSubstrate::from_notebook_dir(dir.path().to_path_buf());
    (substrate, dir)
}

#[test]
fn capture_timestamped_and_raw_match_parsed_docids() {
    let (sub, _guard) = temp_substrate();
    let rec1 = sub
        .capture(&CaptureRequest::timestamped("first kernel note"))
        .unwrap();
    let rec2 = sub
        .capture(&CaptureRequest::raw("- [ ] raw checkbox line"))
        .unwrap();

    assert!(rec1.note_text.ends_with("first kernel note"));
    assert_eq!(rec2.note_text, "- [ ] raw checkbox line");
    assert_eq!(rec1.filepath, rec2.filepath);

    let content = fs::read_to_string(&rec1.filepath).unwrap();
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
fn capture_rejects_empty_and_delimiter_in_body() {
    let (sub, _guard) = temp_substrate();

    let empty = sub.capture(&CaptureRequest::timestamped("   \n\t ")).unwrap_err();
    assert!(matches!(empty, CoreError::InvalidInput(_)));

    let delim = sub
        .capture(&CaptureRequest::raw(format!(
            "line one\n{ENTRY_DELIMITER}\nline two"
        )))
        .unwrap_err();
    assert!(matches!(delim, CoreError::InvalidInput(_)));
}

#[test]
fn capture_handles_missing_trailing_newline_and_stale_sidecar() {
    let (sub, _guard) = temp_substrate();
    fs::create_dir_all(&sub.paths().notebook_dir).unwrap();
    let today = Local::now().date_naive();
    let daily = sub.paths().daily_file_for(today);
    // Simulate a manual external edit with no trailing newline and no sidecar.
    fs::write(&daily, "# manual\nmanual line without newline").unwrap();

    let rec = sub.capture(&CaptureRequest::raw("appended after manual")).unwrap();
    let content = fs::read_to_string(&daily).unwrap();
    let parsed = parse_entries(&content, &daily);
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].docid, rec.docid);
    assert_eq!(parsed[0].line_start, rec.line_start);
    assert_eq!(parsed[0].line_end, rec.line_end);

    // Now corrupt the sidecar with an out-of-date byte count and capture again.
    let sidecar = blink_core::paths::sidecar_path(&daily);
    fs::write(&sidecar, "1:1").unwrap();
    let rec2 = sub.capture(&CaptureRequest::raw("after stale sidecar")).unwrap();
    let parsed2 = parse_entries(&fs::read_to_string(&daily).unwrap(), &daily);
    assert_eq!(parsed2[1].docid, rec2.docid);
    assert_eq!(parsed2[1].line_start, rec2.line_start);
}

#[test]
fn read_by_docid_with_and_without_context() {
    let (sub, _guard) = temp_substrate();
    let r1 = sub.capture(&CaptureRequest::raw("alpha line")).unwrap();
    let r2 = sub
        .capture(&CaptureRequest::raw("beta line one\nbeta line two"))
        .unwrap();

    let res_plain = sub.read(&ReadRequest::docid(&r2.docid, 0)).unwrap();
    assert_eq!(res_plain.body, "beta line one\nbeta line two");
    assert_eq!(res_plain.docid.as_deref(), Some(r2.docid.as_str()));

    let res_hash = sub
        .read(&ReadRequest::docid(format!("#{}", r1.docid), 1))
        .unwrap();
    assert!(res_hash.body.contains("alpha line"));
    assert!(res_hash.body.contains(ENTRY_DELIMITER));

    let missing = sub.read(&ReadRequest::docid("deadbf", 0)).unwrap_err();
    assert!(matches!(missing, CoreError::NotFound(_)));

    let empty = sub.read(&ReadRequest::docid("  ", 0)).unwrap_err();
    assert!(matches!(empty, CoreError::InvalidInput(_)));
}

#[test]
fn read_line_range_file_and_path_traversal_guards() {
    let (sub, _guard) = temp_substrate();
    let rec = sub
        .capture(&CaptureRequest::raw("line a\nline b\nline c"))
        .unwrap();

    let range = sub
        .read(&ReadRequest::line_range(&rec.filepath, 3, 4, 0))
        .unwrap();
    assert_eq!(range.body, "line a\nline b");

    let full = sub.read(&ReadRequest::file(&rec.filepath)).unwrap();
    assert!(full.body.contains("line c"));

    let zero_err = sub
        .read(&ReadRequest::line_range(&rec.filepath, 0, 1, 0))
        .unwrap_err();
    assert!(matches!(zero_err, CoreError::InvalidInput(_)));

    let oob_err = sub
        .read(&ReadRequest::line_range(&rec.filepath, 1, 999, 0))
        .unwrap_err();
    assert!(matches!(oob_err, CoreError::InvalidInput(_)));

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
    sub.capture(&CaptureRequest::raw("rust sports blog")).unwrap();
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
    assert!(recent[1].body.contains("sports"));
}

#[test]
fn mutate_replace_line_entry_and_delete_entry_cas() {
    let (sub, _guard) = temp_substrate();
    let rec1 = sub.capture(&CaptureRequest::raw("keep me")).unwrap();
    let rec2 = sub.capture(&CaptureRequest::raw("edit me")).unwrap();
    let rec3 = sub.capture(&CaptureRequest::raw("delete me")).unwrap();

    // 1. ReplaceLine CAS & CRLF
    let crlf_file = sub.paths().notebook_dir.join("2025-01-01.md");
    fs::write(&crlf_file, "# 2025-01-01\r\n<!-- blink:entry -->\r\nhello\r\n").unwrap();
    sub.mutate(&Mutation::ReplaceLine {
        path: crlf_file.clone(),
        line: 3,
        expected: "hello".into(),
        replacement: "world".into(),
    })
    .unwrap();
    assert_eq!(
        fs::read_to_string(&crlf_file).unwrap(),
        "# 2025-01-01\r\n<!-- blink:entry -->\r\nworld\r\n"
    );

    let cas_err = sub
        .mutate(&Mutation::ReplaceLine {
            path: crlf_file.clone(),
            line: 3,
            expected: "stale".into(),
            replacement: "x".into(),
        })
        .unwrap_err();
    assert!(matches!(cas_err, CoreError::Conflict(_)));

    // 2. ReplaceEntry CAS & docid update
    let receipt = sub
        .mutate(&Mutation::ReplaceEntry {
            docid: rec2.docid.clone(),
            expected_body: "edit me".into(),
            new_body: "edited line 1\nedited line 2".into(),
        })
        .unwrap();
    let new_docid = receipt.new_docid.expect("ReplaceEntry yields new_docid");
    assert_ne!(new_docid, rec2.docid);
    assert_eq!(
        sub.read(&ReadRequest::docid(&new_docid, 0)).unwrap().body,
        "edited line 1\nedited line 2"
    );

    let entry_conflict = sub
        .mutate(&Mutation::ReplaceEntry {
            docid: new_docid.clone(),
            expected_body: "wrong body".into(),
            new_body: "never".into(),
        })
        .unwrap_err();
    assert!(matches!(entry_conflict, CoreError::Conflict(_)));

    // 3. DeleteEntry CAS & preservation of neighbors
    let del_target = sub
        .find(&FindQuery::text("delete me", 1))
        .unwrap()
        .remove(0);
    let del_receipt = sub
        .mutate(&Mutation::DeleteEntry {
            docid: del_target.docid.clone(),
            expected_body: "delete me".into(),
        })
        .unwrap();
    assert_eq!(del_receipt.new_docid, None);
    assert!(matches!(
        sub.read(&ReadRequest::docid(&del_target.docid, 0)),
        Err(CoreError::NotFound(_))
    ));
    assert_eq!(
        sub.read(&ReadRequest::docid(&rec1.docid, 0)).unwrap().body,
        "keep me"
    );
    assert_eq!(
        sub.read(&ReadRequest::docid(&new_docid, 0)).unwrap().body,
        "edited line 1\nedited line 2"
    );
    assert!(rec3.docid != rec1.docid);
}
