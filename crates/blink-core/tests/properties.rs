#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::collections::BTreeMap;

use blink_core::frontmatter::{
    parse_yaml_frontmatter, parse_yaml_frontmatter_strict, patch_frontmatter,
    split_frontmatter_span, PropOp, YamlValue,
};
use blink_core::fs_safe::validate_and_resolve_contained;
use blink_core::{ContentRev, DocId, NotebookName, NotebookRelPath, StableId};

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn choose<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        let idx = (self.next_u64() as usize) % items.len();
        &items[idx]
    }

    fn gen_range(&mut self, upper: usize) -> usize {
        if upper == 0 {
            0
        } else {
            (self.next_u64() as usize) % upper
        }
    }
}

fn gen_scalar(rng: &mut Rng) -> YamlValue {
    let strings = [
        "0123",
        "0x10",
        "0o17",
        "+42",
        "alpha",
        "hello world",
        "plan/2026-12-10",
        "café-note",
        "a: b",
        "pending",
    ];
    match rng.gen_range(5) {
        0 => YamlValue::String((*rng.choose(&strings)).to_string()),
        1 => YamlValue::Bool(rng.gen_range(2) == 0),
        2 => YamlValue::Int((rng.gen_range(200) as i64) - 50),
        3 => YamlValue::Seq(vec![
            YamlValue::String((*rng.choose(&strings)).to_string()),
            YamlValue::String("tag-b".to_string()),
        ]),
        _ => YamlValue::String((*rng.choose(&strings)).to_string()),
    }
}

fn gen_doc(rng: &mut Rng) -> (String, &'static str, String) {
    let eol = if rng.gen_range(3) == 0 { "\r\n" } else { "\n" };
    let initial_status = *rng.choose(&["draft", "active", "0123", "0x10", "true"]);
    let custom_comment = if rng.gen_range(2) == 0 {
        format!("# preserve this comment{eol}")
    } else {
        String::new()
    };
    let obsidian_custom = *rng.choose(&["obsidian_prop", "cssclasses", "custom_scope"]);
    let body = format!(
        "# Title line{eol}{eol}Body paragraph with [[wikilink]] and `code` and #tag.{eol}Second line: caf\u{00e9} \u{1f680}.{eol}"
    );
    let doc = format!(
        "---{eol}id: doc/1{eol}title: Initial Note{eol}{custom_comment}status: {initial_status}{eol}{obsidian_custom}: keep-me-exact{eol}tags:{eol}  - seed{eol}  - base{eol}---{eol}{body}"
    );
    (doc, eol, body)
}

fn gen_prop_op(rng: &mut Rng) -> PropOp {
    let keys = ["status", "kind", "priority", "author", "custom_key"];
    let list_items = ["alpha", "beta", "0123", "0x10", "gamma-item"];
    match rng.gen_range(4) {
        0 => PropOp::Set {
            key: (*rng.choose(&keys)).to_string(),
            value: gen_scalar(rng),
        },
        1 => PropOp::AddToList {
            key: "tags".to_string(),
            values: vec![YamlValue::String((*rng.choose(&list_items)).to_string())],
        },
        2 => PropOp::RemoveFromList {
            key: "tags".to_string(),
            values: vec![YamlValue::String((*rng.choose(&list_items)).to_string())],
        },
        _ => PropOp::Unset {
            key: (*rng.choose(&["author", "priority", "missing_key"])).to_string(),
        },
    }
}

#[test]
fn prop_frontmatter_roundtrip_idempotency_and_untouched_byte_preservation() {
    let mut rng = Rng::new(0x5EED_B11E_CAFE_1024);

    for case_idx in 0..500 {
        let (doc, _eol, body) = gen_doc(&mut rng);
        let op_count = 1 + rng.gen_range(5);
        let ops: Vec<PropOp> = (0..op_count).map(|_| gen_prop_op(&mut rng)).collect();

        let patched = patch_frontmatter(&doc, &ops).unwrap_or_else(|e| {
            panic!("case {case_idx}: patch_frontmatter failed on {ops:?}: {e}")
        });

        let parsed = parse_yaml_frontmatter_strict(&patched).unwrap_or_else(|e| {
            panic!(
                "case {case_idx}: patched YAML invalid for ops {ops:?}: {e}\n---DOC---\n{patched}"
            )
        });

        // Body bytes and untouched properties / comments must be preserved verbatim.
        let (_, body_offset, _) = split_frontmatter_span(&patched).expect("frontmatter exists");
        assert_eq!(
            &patched[body_offset..],
            body,
            "case {case_idx}: body bytes mutated by frontmatter patch {ops:?}"
        );
        assert!(
            patched.contains("id: doc/1"),
            "case {case_idx}: untouched `id` line corrupted"
        );
        assert!(
            patched.contains(": keep-me-exact"),
            "case {case_idx}: untouched Obsidian custom field mutated"
        );

        // Semantic idempotency: re-applying Set/AddToList/Unset produces identical key-value map.
        let idempotent_ops: Vec<PropOp> = ops
            .iter()
            .filter(|op| {
                matches!(
                    op,
                    PropOp::Set { .. } | PropOp::Unset { .. } | PropOp::AddToList { .. }
                )
            })
            .cloned()
            .collect();
        if !idempotent_ops.is_empty() {
            let once = patch_frontmatter(&doc, &idempotent_ops).unwrap();
            let twice = patch_frontmatter(&once, &idempotent_ops).unwrap();
            let map_once: BTreeMap<_, _> =
                parse_yaml_frontmatter(&once).entries.into_iter().collect();
            let map_twice: BTreeMap<_, _> =
                parse_yaml_frontmatter(&twice).entries.into_iter().collect();
            assert_eq!(
                map_once, map_twice,
                "case {case_idx}: repeated Set/AddToList/Unset not idempotent for {idempotent_ops:?}"
            );
        }

        // Exact string spelling for octal/hex-like scalars (`0123`, `0x10`, `+42`).
        for op in ops.iter().rev() {
            if let PropOp::Set { key, value } = op {
                if let YamlValue::String(s) = value {
                    if !ops.iter().rev().take_while(|o| !std::ptr::eq(*o, op)).any(|later| {
                        matches!(later, PropOp::Set { key: k, .. } | PropOp::Unset { key: k } if k == key)
                    }) {
                        assert_eq!(
                            parsed.get(key),
                            Some(&YamlValue::String(s.clone())),
                            "case {case_idx}: plain scalar spelling altered for `{key}`={s:?}"
                        );
                    }
                }
                break;
            }
        }
    }
}

#[test]
fn prop_domain_types_and_path_containment_reject_adversarial_inputs() {
    let mut rng = Rng::new(0xA11_7A22_9900_3344);
    let tmp = tempfile::tempdir().unwrap();
    let nb = tmp.path().join("notebook");
    std::fs::create_dir_all(&nb).unwrap();

    let evil_tokens = [
        "",
        " ",
        ".",
        "..",
        "../secret",
        "a/../../secret",
        "~",
        "~/secret",
        "~\\secret",
        "/etc/passwd",
        "\\windows\\system32",
        "C:\\temp\\a.md",
        "D:relative.md",
        "a:b",
        "bad\0name",
        "bad\nname",
        "CON",
        "CON.md",
        "nul.txt",
        "LPT1.md",
        "com9.yaml",
        "trailingdot.",
        "trailingspace ",
        ".hidden",
        "-dash",
        "a/b/c/d/e",
        "sub//empty",
    ];

    for _ in 0..1000 {
        let a = *rng.choose(&evil_tokens);
        let b = *rng.choose(&evil_tokens);
        let cand = match rng.gen_range(4) {
            0 => a.to_string(),
            1 => format!("{a}/{b}"),
            2 => format!("{a}\\{b}"),
            _ => format!("notes/{a}.md"),
        };

        if let Ok(rel) = NotebookRelPath::parse(&cand) {
            let s = rel.as_str();
            assert!(!s.is_empty());
            assert!(!s.starts_with('/') && !s.starts_with('~'));
            assert!(!s.contains('\0') && !s.split('/').any(|p| p == ".."));
            assert!(
                validate_and_resolve_contained(&nb, std::path::Path::new(s)).is_ok(),
                "accepted NotebookRelPath `{s}` failed containment"
            );
        }

        if let Ok(nb_name) = NotebookName::parse(&cand) {
            let s = nb_name.as_str();
            assert!((1..=4).contains(&s.split('/').count()));
            assert!(!s.split('/').any(|seg| seg == "..") && !s.contains('\\') && !s.contains(':'));
            for seg in nb_name.segments() {
                assert!(!seg.is_empty() && !seg.starts_with('.') && !seg.starts_with('-'));
                assert!(!seg.ends_with(' ') && !seg.ends_with('.'));
            }
        }

        if let Ok(resolved) = validate_and_resolve_contained(&nb, std::path::Path::new(&cand)) {
            assert!(
                resolved.starts_with(&nb),
                "path escaped notebook: `{cand}` -> {}",
                resolved.display()
            );
        }

        // ContentRev and DocId strictness checks
        if let Ok(rev) = ContentRev::parse(&cand) {
            assert_eq!(rev.as_str().len(), 64);
            assert!(rev.as_str().bytes().all(|c| c.is_ascii_hexdigit()));
        }
        if let Ok(docid) = DocId::parse(&cand) {
            assert_eq!(docid.as_str().len(), 6);
        }
        if let Ok(sid) = StableId::parse(&cand) {
            assert!(!sid.as_str().is_empty());
            assert!(!sid.as_str().contains('\0'));
        }
    }

    assert!(NotebookRelPath::parse("./C:/temp/a.md").is_err());
    assert!(NotebookRelPath::parse("./C:\\temp\\a.md").is_err());
    assert!(NotebookRelPath::parse("notes/a:b.md").is_err());

    // Also verify sha256: prefix and # prefix normalization round-trip cleanly.
    let rev = ContentRev::from_bytes(b"hello blink");
    let prefixed = format!("sha256:{}", rev.as_str());
    assert_eq!(ContentRev::parse(&prefixed).unwrap(), rev);
    assert_eq!(DocId::parse("#AbC123").unwrap().as_str(), "abc123");
}

#[test]
fn prop_frontmatter_handles_apostrophes_zero_indented_lists_floats_and_empty_seq() {
    use blink_core::frontmatter::{
        format_yaml_property_lines, parse_yaml_frontmatter, parse_yaml_frontmatter_strict,
        patch_frontmatter, PropOp, YamlValue,
    };

    // 1. Plain scalar apostrophes do not corrupt subsequent keys or duplicate them.
    let doc1 = "---\ntitle: Don't panic\ntags:\n  - work\nstatus: active\n---\n\nBody\n";
    let patched1 = patch_frontmatter(
        doc1,
        &[PropOp::Set {
            key: "title".into(),
            value: YamlValue::String("Fixed".into()),
        }],
    )
    .unwrap();
    let fm1 = parse_yaml_frontmatter_strict(&patched1).unwrap();
    assert_eq!(fm1.title().as_deref(), Some("Fixed"));
    assert_eq!(
        fm1.get("tags"),
        Some(&YamlValue::Seq(vec![YamlValue::String("work".into())]))
    );
    assert_eq!(fm1.get("status"), Some(&YamlValue::String("active".into())));

    let patched1b = patch_frontmatter(
        doc1,
        &[PropOp::Set {
            key: "status".into(),
            value: YamlValue::String("done".into()),
        }],
    )
    .unwrap();
    assert_eq!(patched1b.matches("status:").count(), 1, "{patched1b}");

    // 2. Zero-indented YAML block sequences with colons do not truncate find_key_span.
    let doc2 = "---\ntags:\n- work\n- https://example.com\n---\n\nBody\n";
    let patched2 = patch_frontmatter(
        doc2,
        &[PropOp::AddToList {
            key: "tags".into(),
            values: vec![YamlValue::String("urgent".into())],
        }],
    )
    .unwrap();
    let fm2 = parse_yaml_frontmatter_strict(&patched2).unwrap();
    assert_eq!(
        fm2.get("tags"),
        Some(&YamlValue::Seq(vec![
            YamlValue::String("work".into()),
            YamlValue::String("https://example.com".into()),
            YamlValue::String("urgent".into()),
        ]))
    );

    // 3. Non-canonical YAML floats emit valid RFC 8259 JSON numbers.
    let doc3 = "---\nid: f1\nweight: .5\nwhole: 1.\nsigned: +1.5\n---\n";
    let json3 = parse_yaml_frontmatter(doc3).to_json_string();
    assert!(json3.contains("\"weight\":0.5"), "{json3}");
    assert!(json3.contains("\"whole\":1.0"), "{json3}");
    assert!(json3.contains("\"signed\":1.5"), "{json3}");

    // 4. Empty Seq inside first map key of sequence preserves empty list instead of Null.
    let lines4 = format_yaml_property_lines(
        "items",
        &YamlValue::Seq(vec![YamlValue::Map(vec![
            ("empty".into(), YamlValue::Seq(vec![])),
            ("k".into(), YamlValue::Int(1)),
        ])]),
    );
    let doc4 = format!("---\n{}\n---\n", lines4.join("\n"));
    let fm4 = parse_yaml_frontmatter_strict(&doc4).unwrap();
    assert_eq!(
        fm4.get("items"),
        Some(&YamlValue::Seq(vec![YamlValue::Map(vec![
            ("empty".into(), YamlValue::Seq(vec![])),
            ("k".into(), YamlValue::Int(1)),
        ])]))
    );

    // 5. Block scalars (|, >, |-, |2), flow lists with column-0 URLs, mid-scalar quotes,
    //    column-0 comments inside blocks, duplicate keys, control chars in keys, and scalar aliases as keys.
    let doc5 = concat!(
        "---\n",
        "title: rock 'n roll and say \"hi\n",
        "desc: |-\n",
        "  line with \"unclosed quote\n",
        "  fake_key: value\n",
        "\n",
        "  # indented comment\n",
        "links: [\n",
        "  https://example.com,\n",
        "  \"https://second.example.com\"\n",
        "]\n",
        "tags:\n",
        "  - alpha\n",
        "# mid-block comment\n",
        "  - beta\n",
        "# trailing section comment\n",
        "dup: first\n",
        "dup: second\n",
        "anchor_k: &k status\n",
        "*k : draft\n",
        "---\n\nBody\n",
    );
    let patched5 = patch_frontmatter(
        doc5,
        &[
            PropOp::Set {
                key: "desc".into(),
                value: YamlValue::String("new desc".into()),
            },
            PropOp::AddToList {
                key: "tags".into(),
                values: vec![YamlValue::String("gamma".into())],
            },
            PropOp::Set {
                key: "dup".into(),
                value: YamlValue::String("final".into()),
            },
            PropOp::Set {
                key: "status".into(),
                value: YamlValue::String("published".into()),
            },
        ],
    )
    .unwrap();
    let fm5 = parse_yaml_frontmatter_strict(&patched5).unwrap();
    assert_eq!(fm5.title().as_deref(), Some("rock 'n roll and say \"hi"));
    assert_eq!(fm5.get("desc"), Some(&YamlValue::String("new desc".into())));
    assert_eq!(
        fm5.get("links"),
        Some(&YamlValue::Seq(vec![
            YamlValue::String("https://example.com".into()),
            YamlValue::String("https://second.example.com".into()),
        ]))
    );
    assert_eq!(
        fm5.get("tags"),
        Some(&YamlValue::Seq(vec![
            YamlValue::String("alpha".into()),
            YamlValue::String("beta".into()),
            YamlValue::String("gamma".into()),
        ]))
    );
    assert_eq!(fm5.get("dup"), Some(&YamlValue::String("final".into())));
    assert_eq!(patched5.matches("dup:").count(), 1, "{patched5}");
    assert!(patched5.contains("# trailing section comment\n"));
    assert_eq!(
        fm5.get("status"),
        Some(&YamlValue::String("published".into()))
    );

    // Unset removes all duplicate occurrences.
    let unset5 = patch_frontmatter(&patched5, &[PropOp::Unset { key: "dup".into() }]).unwrap();
    assert_eq!(unset5.matches("dup:").count(), 0, "{unset5}");
    assert_eq!(
        parse_yaml_frontmatter_strict(&unset5).unwrap().get("dup"),
        None
    );

    // Control characters in property keys are rejected, and NotebookName rejects reserved names & inner whitespace.
    assert!(patch_frontmatter(
        "---\na: 1\n---\n",
        &[PropOp::Set {
            key: "bad\x07key".into(),
            value: YamlValue::Int(1),
        }],
    )
    .is_err());
    assert!(NotebookName::parse("con").is_err());
    assert!(NotebookName::parse("work/NUL.md").is_err());
    assert!(NotebookName::parse("work/ sub").is_err());
    assert!(NotebookName::parse("work/sub\t/leaf").is_err());
    assert!(NotebookName::parse("work /sub").is_err());
    assert!(validate_and_resolve_contained(
        std::path::Path::new("/tmp"),
        std::path::Path::new("~alice/secret.md")
    )
    .is_err());
}
