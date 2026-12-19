#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::fs;
use std::path::PathBuf;

use blink_core::frontmatter::{
    encode_yaml_scalar, parse_yaml_frontmatter, parse_yaml_frontmatter_strict, patch_frontmatter,
    PropOp, YamlValue,
};
use blink_core::fs_safe::compute_rev;
use blink_core::{
    CapturePort, CaptureRequest, CoreError, MarkdownSubstrate, MutatePort, Mutation, ReadPort,
    ReadRequest,
};
use chrono::Local;

fn temp_substrate() -> (MarkdownSubstrate, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let substrate = MarkdownSubstrate::from_notebook_dir(dir.path().to_path_buf());
    (substrate, dir)
}

#[cfg(unix)]
#[test]
fn rejects_internal_symlinks_on_read_write_create_and_daily_append() {
    use std::os::unix::fs::symlink;

    let (sub, _guard) = temp_substrate();
    let outside = tempfile::tempdir().unwrap();
    let nb = &sub.paths().notebook_dir;
    fs::create_dir_all(nb).unwrap();

    // 1. Symlinked notes/ directory rejects CreateNote
    symlink(outside.path(), nb.join("notes")).unwrap();
    let err = sub
        .mutate(&Mutation::CreateNote {
            title: "Evil Zettel".into(),
            body: "escaped".into(),
            tags: vec![],
            aliases: vec![],
        })
        .unwrap_err();
    assert!(matches!(err, CoreError::InvalidInput(_)), "got: {err:?}");
    fs::remove_file(nb.join("notes")).unwrap();

    // 2. Symlinked intermediate directory on uncreated file rejects PutFile & Read
    fs::create_dir_all(nb.join("notes")).unwrap();
    symlink(outside.path(), nb.join("notes").join("evil")).unwrap();
    let put_err = sub
        .mutate(&Mutation::PutFile {
            path: PathBuf::from("notes/evil/new.md"),
            content: "# escape\n".into(),
            expect_rev: None,
            create_only: true,
        })
        .unwrap_err();
    assert!(matches!(put_err, CoreError::InvalidInput(_)));
    let read_err = sub
        .read(&ReadRequest::file("notes/evil/new.md"))
        .unwrap_err();
    assert!(matches!(read_err, CoreError::InvalidInput(_)));

    // 3. Internal symlink alias (notes/alias.md -> notes/secret.md) rejects Read & PutFile
    let secret = nb.join("notes").join("secret.md");
    fs::write(&secret, "# Secret\n").unwrap();
    symlink(&secret, nb.join("notes").join("alias.md")).unwrap();
    let alias_read = sub.read(&ReadRequest::file("notes/alias.md")).unwrap_err();
    assert!(matches!(alias_read, CoreError::InvalidInput(_)));
    let alias_put = sub
        .mutate(&Mutation::PutFile {
            path: PathBuf::from("notes/alias.md"),
            content: "# overwritten\n".into(),
            expect_rev: None,
            create_only: false,
        })
        .unwrap_err();
    assert!(matches!(alias_put, CoreError::InvalidInput(_)));

    // 4. Symlinked daily file rejects capture
    let today_file = sub.paths().daily_file_for(Local::now().date_naive());
    let outside_daily = outside.path().join("daily.md");
    fs::write(&outside_daily, "# 2026-12-08\n").unwrap();
    symlink(&outside_daily, &today_file).unwrap();
    let daily_err = sub
        .capture(&CaptureRequest::raw("should fail"))
        .unwrap_err();
    assert!(matches!(daily_err, CoreError::InvalidInput(_)));
}

#[test]
fn yaml_frontmatter_obsidian_props_preservation_and_injection_guards() {
    let (sub, _guard) = temp_substrate();
    let original = concat!(
        "---\n",
        "# human section comment\n",
        "id: auth/jwt-rotation\n",
        "title: \"JWT Rotation\"\n",
        "rating: 4.5\n",
        "published: true\n",
        "due: 2026-12-31\n",
        "project: \"[[Auth Redesign]]\"\n",
        "tags:\n",
        "  - security\n",
        "episodes:\n",
        "  - path: docs/solutions/auth.md\n",
        "    kind: fix\n",
        "    sha256: abcdef123456\n",
        "provenance:\n",
        "  source: human\n",
        "  nested:\n",
        "    actor: alice\n",
        "---\n",
        "\n",
        "Body text with a horizontal rule below:\n",
        "---\n",
        "\n",
        "status: spoofed_in_body\n",
    );

    let put = sub
        .mutate(&Mutation::PutFile {
            path: PathBuf::from("learnings/auth/jwt.md"),
            content: original.to_string(),
            expect_rev: None,
            create_only: true,
        })
        .unwrap();
    let rev1 = put.new_rev.clone().unwrap();
    assert_eq!(put.stable_id.as_deref(), Some("auth/jwt-rotation"));

    // Verify Obsidian types & nested maps parsed cleanly, ignoring body `---`
    let read1 = sub
        .read(&ReadRequest::stable_id("auth/jwt-rotation"))
        .unwrap();
    assert_eq!(read1.rev, compute_rev(original.as_bytes()));
    let fm = parse_yaml_frontmatter(&read1.body);
    assert_eq!(fm.get("status"), None);
    assert_eq!(fm.get("published"), Some(&YamlValue::Bool(true)));
    assert_eq!(fm.get("due").map(YamlValue::value_type_str), Some("date"));
    assert_eq!(
        fm.get("rating").map(YamlValue::value_type_str),
        Some("number")
    );
    assert!(matches!(fm.get("episodes"), Some(YamlValue::Seq(_))));
    assert!(matches!(fm.get("provenance"), Some(YamlValue::Map(_))));

    // AmendFile: set scalar, dedup AddToList on tags, promote scalar->list, remove, unset
    let amend1 = sub
        .mutate(&Mutation::AmendFile {
            path: PathBuf::from("learnings/auth/jwt.md"),
            expect_rev: rev1.clone(),
            prop_ops: vec![
                PropOp::Set {
                    key: "status".into(),
                    value: YamlValue::String("active".into()),
                },
                PropOp::AddToList {
                    key: "tags".into(),
                    values: vec![
                        YamlValue::String("security".into()),
                        YamlValue::String("jwt".into()),
                    ],
                },
                PropOp::AddToList {
                    key: "project".into(),
                    values: vec![YamlValue::String("[[Platform Core]]".into())],
                },
                PropOp::RemoveFromList {
                    key: "tags".into(),
                    values: vec![YamlValue::String("security".into())],
                },
                PropOp::Unset {
                    key: "rating".into(),
                },
            ],
            replace_body: None,
        })
        .unwrap();
    let rev2 = amend1.new_rev.clone().unwrap();
    assert_ne!(rev1, rev2);

    let read2 = sub
        .read(&ReadRequest::file("learnings/auth/jwt.md"))
        .unwrap();
    // Comments, nested episodes, nested provenance, and body horizontal rule remain byte-identical!
    assert!(read2.body.contains("# human section comment\n"));
    assert!(read2.body.contains(
        "episodes:\n  - path: docs/solutions/auth.md\n    kind: fix\n    sha256: abcdef123456\n"
    ));
    assert!(read2
        .body
        .contains("provenance:\n  source: human\n  nested:\n    actor: alice\n"));
    assert!(read2
        .body
        .ends_with("\nBody text with a horizontal rule below:\n---\n\nstatus: spoofed_in_body\n"));
    let fm2 = parse_yaml_frontmatter(&read2.body);
    assert_eq!(fm2.get("rating"), None);
    assert_eq!(fm2.tags(), vec!["jwt".to_string()]);
    assert_eq!(
        fm2.get("project"),
        Some(&YamlValue::Seq(vec![
            YamlValue::String("[[Auth Redesign]]".into()),
            YamlValue::String("[[Platform Core]]".into()),
        ]))
    );

    // YAML scalar injection tests: newlines, booleans, wikilinks safely quoted & round-trip
    for dangerous in [
        "ok\nstatus: active\n---",
        "yes",
        "true",
        "[[Linked Note]]",
        "12345",
        "colon: value # comment",
    ] {
        let encoded = encode_yaml_scalar(&YamlValue::String(dangerous.into()));
        assert!(
            encoded.starts_with('"'),
            "expected quoted for {dangerous:?}, got {encoded}"
        );
        let patched = patch_frontmatter(
            "---\ntitle: base\n---\n\nbody\n",
            &[PropOp::Set {
                key: "title".into(),
                value: YamlValue::String(dangerous.into()),
            }],
        )
        .unwrap();
        let reparsed = parse_yaml_frontmatter_strict(&patched).unwrap();
        assert_eq!(reparsed.title().as_deref(), Some(dangerous));
    }
}

#[test]
fn put_file_verbatim_crlf_cas_and_recursive_listing_contracts() {
    let (sub, _guard) = temp_substrate();

    // Verbatim CRLF round-trip
    let crlf_doc =
        "---\r\nid: plan/1\r\ntitle: \"CRLF Plan\"\r\n---\r\n\r\nLine one\r\nLine two\r\n";
    let put = sub
        .mutate(&Mutation::PutFile {
            path: PathBuf::from("plans/p1.md"),
            content: crlf_doc.to_string(),
            expect_rev: None,
            create_only: true,
        })
        .unwrap();
    let rev = put.new_rev.unwrap();
    assert_eq!(rev, compute_rev(crlf_doc.as_bytes()));
    let got = sub.read(&ReadRequest::file("plans/p1.md")).unwrap();
    assert_eq!(got.body, crlf_doc);
    assert_eq!(got.rel_path, "plans/p1.md");

    // create_only conflict
    let dup = sub
        .mutate(&Mutation::PutFile {
            path: PathBuf::from("plans/p1.md"),
            content: crlf_doc.to_string(),
            expect_rev: None,
            create_only: true,
        })
        .unwrap_err();
    assert!(matches!(dup, CoreError::Conflict(_)));

    // expect_rev mismatch conflict
    let stale = sub
        .mutate(&Mutation::PutFile {
            path: PathBuf::from("plans/p1.md"),
            content: "changed".into(),
            expect_rev: Some("0".repeat(64)),
            create_only: false,
        })
        .unwrap_err();
    assert!(matches!(stale, CoreError::Conflict(_)));

    // Duplicate stable_id conflict across two different paths
    let dup_id = sub
        .mutate(&Mutation::PutFile {
            path: PathBuf::from("plans/p2.md"),
            content: "---\nid: plan/1\ntitle: Dup\n---\n\nbody\n".into(),
            expect_rev: None,
            create_only: true,
        })
        .unwrap_err();
    assert!(matches!(dup_id, CoreError::Conflict(_)));

    // Recursive list_files skips .git, .blink-tmp-*, archive, trails, and conflicted copies
    let nb = &sub.paths().notebook_dir;
    fs::create_dir_all(nb.join(".git")).unwrap();
    fs::write(nb.join(".git/ignored.md"), "# git\n").unwrap();
    fs::create_dir_all(nb.join("archive")).unwrap();
    fs::write(nb.join("archive/2020-01-01.md"), "# old\n").unwrap();
    fs::create_dir_all(nb.join("trails/t1")).unwrap();
    fs::write(nb.join("trails/t1/001.md"), "# trail\n").unwrap();
    fs::write(nb.join(".blink-tmp-123.md"), "# temp\n").unwrap();
    fs::write(nb.join("plans/p1 (conflicted copy).md"), "# conflict\n").unwrap();
    fs::create_dir_all(nb.join("learnings/auth")).unwrap();
    fs::write(nb.join("learnings/auth/jwt.md"), "# jwt\n").unwrap();

    let listed = sub.list_files(None).unwrap();
    let rels: Vec<String> = listed
        .iter()
        .map(|p| sub.paths().rel_path(p).unwrap())
        .collect();
    assert!(rels.contains(&"plans/p1.md".to_string()));
    assert!(rels.contains(&"learnings/auth/jwt.md".to_string()));
    assert!(!rels.iter().any(|r| r.contains(".git")));
    assert!(!rels.iter().any(|r| r.starts_with("archive/")));
    assert!(!rels.iter().any(|r| r.starts_with("trails/")));
    assert!(!rels.iter().any(|r| r.contains(".blink-tmp-")));
    assert!(!rels.iter().any(|r| r.contains("conflicted copy")));
}

#[test]
fn yaml_bom_trailing_space_fences_radix_quoting_multiline_scalars_and_windows_traversal() {
    let (sub, _guard) = temp_substrate();

    // 1. BOM + trailing-space fences + LF header + CRLF body: preserve header LF & BOM cleanly
    let bom_doc =
        "\u{FEFF}--- \t\nid: bom/1\ntitle: \"BOM Test\"\n---   \n\nBody with\r\nCRLF.\r\n";
    let put = sub
        .mutate(&Mutation::PutFile {
            path: PathBuf::from("notes/bom.md"),
            content: bom_doc.to_string(),
            expect_rev: None,
            create_only: true,
        })
        .unwrap();
    let amended = sub
        .mutate(&Mutation::AmendFile {
            path: PathBuf::from("notes/bom.md"),
            expect_rev: put.new_rev.unwrap(),
            prop_ops: vec![PropOp::Set {
                key: "status".into(),
                value: YamlValue::String("active".into()),
            }],
            replace_body: None,
        })
        .unwrap();
    let got = sub.read(&ReadRequest::file("notes/bom.md")).unwrap();
    assert!(got.body.starts_with("\u{FEFF}---\n"));
    assert!(got.body.contains("status: active\n---\n"));
    assert!(got.body.ends_with("Body with\r\nCRLF.\r\n"));
    assert_ne!(amended.prev_rev, amended.new_rev);

    // 2. Radix / YAML 1.1 keywords / merge key safely quoted and round-tripped
    for tricky in [
        "0x10", "0o17", "0b101", "0123", "y", "n", "Y", "N", "<<", "nan", "inf",
    ] {
        let patched = patch_frontmatter(
            "---\ntitle: base\n---\n\nbody\n",
            &[PropOp::Set {
                key: "code".into(),
                value: YamlValue::String(tricky.into()),
            }],
        )
        .unwrap();
        let parsed = parse_yaml_frontmatter_strict(&patched).unwrap();
        assert_eq!(parsed.get("code"), Some(&YamlValue::String(tricky.into())));
    }

    // 3. Multiline quoted scalar containing `key:` line must not confuse find_key_span
    let multiline =
        "---\ndesc: \"line1\n  other: not_a_top_key\n  line3\"\nstatus: draft\n---\n\nhi\n";
    let patched_ml = patch_frontmatter(
        multiline,
        &[PropOp::Set {
            key: "desc".into(),
            value: YamlValue::String("replaced".into()),
        }],
    )
    .unwrap();
    let reparsed_ml = parse_yaml_frontmatter_strict(&patched_ml).unwrap();
    assert_eq!(
        reparsed_ml.get("desc"),
        Some(&YamlValue::String("replaced".into()))
    );
    assert_eq!(reparsed_ml.get("other"), None);
    assert_eq!(
        reparsed_ml.get("status"),
        Some(&YamlValue::String("draft".into()))
    );

    // 4. Multi-document YAML frontmatter is rejected by strict parse
    let multi_err = sub
        .mutate(&Mutation::PutFile {
            path: PathBuf::from("notes/multi.md"),
            content: "---\nid: x\n...\nid: y\n---\n\nhi\n".into(),
            expect_rev: None,
            create_only: true,
        })
        .unwrap_err();
    assert!(matches!(multi_err, CoreError::InvalidInput(_)));

    // 5. Win32 trailing space/dot traversal components rejected
    let win_escape = sub
        .mutate(&Mutation::PutFile {
            path: PathBuf::from("notes/.. /.. /evil.md"),
            content: "nope".into(),
            expect_rev: None,
            create_only: true,
        })
        .unwrap_err();
    assert!(matches!(win_escape, CoreError::InvalidInput(_)));
}

#[cfg(unix)]
#[test]
fn unix_hard_link_append_and_find_symlink_guards() {
    use std::os::unix::fs::symlink;

    use blink_core::{FindPort, FindQuery};

    let (sub, _guard) = temp_substrate();
    let outside = tempfile::tempdir().unwrap();
    let outside_secret = outside.path().join("secret.md");
    fs::write(&outside_secret, "TOP_SECRET_OUTSIDE\n").unwrap();

    // Plant a symlink inside notebook; FindPort::find skips it rather than reading outside
    fs::create_dir_all(&sub.paths().notebook_dir).unwrap();
    let today_name = Local::now().format("%Y-%m-%d").to_string();
    symlink(
        &outside_secret,
        sub.paths().notebook_dir.join("2026-01-02.md"),
    )
    .unwrap();
    let hits = sub
        .find(&FindQuery::text("TOP_SECRET_OUTSIDE", 10))
        .unwrap();
    assert!(hits.is_empty());

    // Plant a hard link for today's daily file inside the notebook (if same filesystem) and check append refusal
    let today_file = sub.paths().notebook_dir.join(format!("{today_name}.md"));
    let extra_link = outside.path().join("outside-link.md");
    fs::write(&extra_link, format!("# {today_name}\n\n")).unwrap();
    if fs::hard_link(&extra_link, &today_file).is_ok() {
        let cap_err = sub
            .capture(&CaptureRequest::timestamped("should not leak via hardlink"))
            .unwrap_err();
        assert!(matches!(cap_err, CoreError::InvalidInput(_)));
    }
}

#[test]
fn cross_platform_hard_link_reserved_names_append_caps_and_plain_scalars() {
    let (sub, _guard) = temp_substrate();

    // 1. Cross-platform hard-link refusal on daily append (covers Unix + Windows)
    fs::create_dir_all(&sub.paths().notebook_dir).unwrap();
    let today_name = Local::now().format("%Y-%m-%d").to_string();
    let today_file = sub.paths().notebook_dir.join(format!("{today_name}.md"));
    let extra_link = sub.paths().notebook_dir.join("notes/hardlink-target.md");
    fs::create_dir_all(extra_link.parent().unwrap()).unwrap();
    fs::write(&extra_link, format!("# {today_name}\n\n")).unwrap();
    if fs::hard_link(&extra_link, &today_file).is_ok() {
        let cap_err = sub
            .capture(&CaptureRequest::timestamped("hardlink capture blocked"))
            .unwrap_err();
        assert!(matches!(cap_err, CoreError::InvalidInput(_)));
        fs::remove_file(&today_file).unwrap();
    }

    // 2. Windows reserved DOS device names & trailing dot/space rejected
    for bad in [
        "notes/nul.md",
        "notes/CON",
        "notes/aux.txt",
        "notes/com1.md",
        "notes/a.md.",
        "notes/a.md ",
    ] {
        let err = sub
            .mutate(&Mutation::PutFile {
                path: PathBuf::from(bad),
                content: "nope\n".into(),
                expect_rev: None,
                create_only: true,
            })
            .unwrap_err();
        assert!(
            matches!(err, CoreError::InvalidInput(_)),
            "expected InvalidInput for `{bad}`, got {err:?}"
        );
    }

    // 3. Plain YAML scalar spelling (`0123`, `0x10`, `0o17`) preserved without colliding with `123`
    sub.mutate(&Mutation::PutFile {
        path: PathBuf::from("notes/lead-zero.md"),
        content: "---\nid: 0123\nhex_code: 0x10\noct_code: 0o17\ntags:\n  - a\n---\n\nbody\n"
            .into(),
        expect_rev: None,
        create_only: true,
    })
    .unwrap();
    let dup = sub
        .mutate(&Mutation::PutFile {
            path: PathBuf::from("notes/dec-123.md"),
            content: "---\nid: 123\n---\n\nbody\n".into(),
            expect_rev: None,
            create_only: true,
        })
        .unwrap();
    assert_eq!(dup.stable_id.as_deref(), Some("123"));
    let dup_0123 = sub
        .mutate(&Mutation::PutFile {
            path: PathBuf::from("notes/dup-lead-zero.md"),
            content: "---\nid: 0123\n---\n\nbody\n".into(),
            expect_rev: None,
            create_only: true,
        })
        .unwrap_err();
    assert!(matches!(dup_0123, CoreError::Conflict(_)));

    let lead_read = sub
        .read(&ReadRequest::file(
            sub.paths().notebook_dir.join("notes/lead-zero.md"),
        ))
        .unwrap();
    assert_eq!(lead_read.stable_id.as_deref(), Some("0123"));
    let amend_rec = sub
        .mutate(&Mutation::AmendFile {
            path: PathBuf::from("notes/lead-zero.md"),
            expect_rev: lead_read.rev,
            prop_ops: vec![PropOp::AddToList {
                key: "tags".into(),
                values: vec![YamlValue::String("b".into())],
            }],
            replace_body: None,
        })
        .unwrap();
    let after_amend = sub.read(&ReadRequest::file(&amend_rec.path)).unwrap();
    let fm = parse_yaml_frontmatter_strict(&after_amend.body).unwrap();
    assert_eq!(fm.id().as_deref(), Some("0123"));
    assert_eq!(fm.get("hex_code"), Some(&YamlValue::String("0x10".into())));
    assert_eq!(fm.get("oct_code"), Some(&YamlValue::String("0o17".into())));

    // 4. Append near 16 MiB cap refuses before overflowing & uniqueness scan fails closed on >16 MiB file
    let near_limit = "a".repeat((blink_core::fs_safe::MAX_NOTE_BYTES as usize) - 10);
    fs::write(&today_file, &near_limit).unwrap();
    let cap_err = sub
        .capture(&CaptureRequest::timestamped("this pushes past 16 MiB cap"))
        .unwrap_err();
    assert!(matches!(cap_err, CoreError::InvalidInput(_)));
    assert_eq!(
        fs::metadata(&today_file).unwrap().len(),
        near_limit.len() as u64
    );

    let oversize = "b".repeat((blink_core::fs_safe::MAX_NOTE_BYTES as usize) + 32);
    let big_path = sub.paths().notebook_dir.join("notes/oversize.md");
    fs::write(&big_path, oversize).unwrap();
    let fail_closed = sub
        .mutate(&Mutation::PutFile {
            path: PathBuf::from("notes/another-id.md"),
            content: "---\nid: unique-check\n---\n\nhi\n".into(),
            expect_rev: None,
            create_only: true,
        })
        .unwrap_err();
    assert!(matches!(fail_closed, CoreError::InvalidInput(_)));

    // 5. Markdown-only & tilde containment: PutFile rejects dotfiles, non-.md files, and `~/...`.
    for bad_path in ["index.sqlite", ".blink.lock", "notes/foo.txt", "~/evil.md"] {
        let err = sub
            .mutate(&Mutation::PutFile {
                path: PathBuf::from(bad_path),
                content: "hi\n".into(),
                expect_rev: None,
                create_only: true,
            })
            .unwrap_err();
        assert!(
            matches!(err, CoreError::InvalidInput(_)),
            "expected InvalidInput for `{bad_path}`, got {err:?}"
        );
    }
}

#[test]
fn sidecar_trailing_nl_overflow_empty_putfile_md_case_and_nested_notes_contracts() {
    use blink_core::markdown::{is_zettel_content, parse_entries};
    use blink_core::{FindPort, FindQuery};

    let (sub, _guard) = temp_substrate();
    let nb = &sub.paths().notebook_dir;
    fs::create_dir_all(nb).unwrap();

    // 1. Empty PutFile records line_count = 0 (not 1) and line_start = 0, line_end = 0.
    let empty_put = sub
        .mutate(&Mutation::PutFile {
            path: PathBuf::from("notes/empty.md"),
            content: String::new(),
            expect_rev: None,
            create_only: true,
        })
        .unwrap();
    assert_eq!((empty_put.line_start, empty_put.line_end), (0, 0));
    let empty_sidecar = fs::read_to_string(sub.paths().sidecar_path(&empty_put.path)).unwrap();
    assert_eq!(empty_sidecar.trim(), "0:0:1");

    // 2. sha256: prefix accepted on PutFile and AmendFile expect_rev.
    let put_pref = sub
        .mutate(&Mutation::PutFile {
            path: PathBuf::from("notes/sub/spec.MD"),
            content: "---\nid: spec/nested\ntitle: Nested Spec\n---\n\nAlpha\n".into(),
            expect_rev: None,
            create_only: true,
        })
        .unwrap();
    let rev_prefixed = format!("sha256:{}", put_pref.new_rev.unwrap());
    let amended_pref = sub
        .mutate(&Mutation::AmendFile {
            path: PathBuf::from("notes/sub/spec.MD"),
            expect_rev: rev_prefixed,
            prop_ops: vec![PropOp::Set {
                key: "status".into(),
                value: YamlValue::String("ready".into()),
            }],
            replace_body: None,
        })
        .unwrap();
    assert!(amended_pref.new_rev.is_some());

    // 3. Uppercase .MD & nested notes/sub/ files are visible to list_files, FindPort, ReadPort, and uniqueness scan.
    let listed = sub.list_files(None).unwrap();
    assert!(listed.iter().any(|p| p.ends_with("notes/sub/spec.MD")));
    let found_id = sub.read(&ReadRequest::stable_id("spec/nested")).unwrap();
    assert_eq!(found_id.rel_path, "notes/sub/spec.MD");
    let find_hits = sub.find(&FindQuery::text("Alpha", 10)).unwrap();
    assert_eq!(find_hits.len(), 1);
    let dup_err = sub
        .mutate(&Mutation::PutFile {
            path: PathBuf::from("other.md"),
            content: "---\nid: spec/nested\n---\n\nhi\n".into(),
            expect_rev: None,
            create_only: true,
        })
        .unwrap_err();
    assert!(matches!(dup_err, CoreError::Conflict(_)));

    // 4. ReadTarget::DocId and StableId skip unrelated non-UTF-8 files.
    fs::write(nb.join("corrupt.md"), [0xff, 0xfe, 0xfd]).unwrap();
    assert!(sub.read(&ReadRequest::stable_id("spec/nested")).is_ok());
    assert!(sub
        .read(&ReadRequest::docid(amended_pref.new_docid.unwrap(), 0))
        .is_ok());
    fs::remove_file(nb.join("corrupt.md")).unwrap();

    // 5. Legacy <len>:<lines> or :0 sidecar with missing trailing newline falls back safely and adds newline.
    let today = Local::now().date_naive();
    let daily = sub.paths().daily_file_for(today);
    let body_no_nl = "# 2026-12-19\n- no trailing newline";
    fs::write(&daily, body_no_nl).unwrap();
    let sidecar = sub.paths().sidecar_path(&daily);
    fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
    fs::write(&sidecar, format!("{}:2:0", body_no_nl.len())).unwrap();
    let rec_after_0 = sub.capture(&CaptureRequest::raw("next line")).unwrap();
    let daily_text = fs::read_to_string(&daily).unwrap();
    assert!(daily_text.contains("- no trailing newline\n- next line\n"));
    let parsed_daily = parse_entries(&daily_text, &daily);
    assert_eq!(parsed_daily[1].docid, rec_after_0.docid);

    // 6. Crafted u32::MAX sidecar fails cleanly with InvalidInput instead of overflowing.
    let len_now = fs::metadata(&daily).unwrap().len();
    fs::write(&sidecar, format!("{len_now}:{}:1", u32::MAX)).unwrap();
    let overflow_err = sub.capture(&CaptureRequest::raw("overflow")).unwrap_err();
    assert!(matches!(overflow_err, CoreError::InvalidInput(_)));
    let _ = fs::remove_file(&sidecar);

    // 7. is_zettel_content handles BOM, requires closing fence, and ReplaceEntry preserves non-notes Zettel prose.
    assert!(is_zettel_content(
        "\u{FEFF}---\nid: x\n---\n\nhi\n",
        &nb.join("2026-01-01.md")
    ));
    assert!(!is_zettel_content(
        "---\n- lone hr bullet\n",
        &nb.join("2026-01-01.md")
    ));
    assert!(!is_zettel_content(
        "   ---\nid: x\n---\n",
        &nb.join("2026-01-01.md")
    ));
    assert!(is_zettel_content("plain", &nb.join("notes/sub/spec.MD")));

    let non_notes_zettel = sub
        .mutate(&Mutation::PutFile {
            path: PathBuf::from("learnings/z.md"),
            content: "---\nid: learn/1\ntitle: Z\n---\n\nOriginal prose.\n".into(),
            expect_rev: None,
            create_only: true,
        })
        .unwrap();
    let replaced_z = sub
        .mutate(&Mutation::ReplaceEntry {
            docid: non_notes_zettel.new_docid.unwrap(),
            expected_body: "Original prose.".into(),
            new_body: "Updated prose.".into(),
        })
        .unwrap();
    assert_eq!(
        sub.read(&ReadRequest::docid(replaced_z.new_docid.unwrap(), 0))
            .unwrap()
            .body,
        "Updated prose."
    );

    // 8. ReplaceLine validates YAML and stable_id uniqueness and returns updated stable_id.
    let bad_yaml_edit = sub
        .mutate(&Mutation::ReplaceLine {
            path: PathBuf::from("learnings/z.md"),
            line: 2,
            expected: "id: learn/1".into(),
            replacement: "id: [unclosed".into(),
        })
        .unwrap_err();
    assert!(matches!(bad_yaml_edit, CoreError::InvalidInput(_)));

    let dup_id_edit = sub
        .mutate(&Mutation::ReplaceLine {
            path: PathBuf::from("learnings/z.md"),
            line: 2,
            expected: "id: learn/1".into(),
            replacement: "id: spec/nested".into(),
        })
        .unwrap_err();
    assert!(matches!(dup_id_edit, CoreError::Conflict(_)));

    let valid_id_edit = sub
        .mutate(&Mutation::ReplaceLine {
            path: PathBuf::from("learnings/z.md"),
            line: 2,
            expected: "id: learn/1".into(),
            replacement: "id: learn/2".into(),
        })
        .unwrap();
    assert_eq!(valid_id_edit.stable_id.as_deref(), Some("learn/2"));
}
