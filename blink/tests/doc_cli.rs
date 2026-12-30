#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::Value;

fn write_stdin_ignoring_broken_pipe(child: &mut std::process::Child, data: &[u8]) {
    if let Some(mut stdin) = child.stdin.take() {
        if let Err(err) = stdin.write_all(data) {
            if err.kind() != std::io::ErrorKind::BrokenPipe {
                panic!("failed writing child stdin: {err}");
            }
        }
    }
}

fn run_blink(home: &Path, args: &[&str], stdin_data: Option<&str>) -> std::process::Output {
    let bin = env!("CARGO_BIN_EXE_blink");
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .env("BLINK_HOME", home)
        .env_remove("BLINK_NOTEBOOK");
    if stdin_data.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

    let mut child = cmd.spawn().unwrap();
    if let Some(data) = stdin_data {
        write_stdin_ignoring_broken_pipe(&mut child, data.as_bytes());
    }
    child.wait_with_output().unwrap()
}

fn run_blink_bytes(home: &Path, args: &[&str], stdin_data: &[u8]) -> std::process::Output {
    let bin = env!("CARGO_BIN_EXE_blink");
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .env("BLINK_HOME", home)
        .env_remove("BLINK_NOTEBOOK")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().unwrap();
    write_stdin_ignoring_broken_pipe(&mut child, stdin_data);
    child.wait_with_output().unwrap()
}

fn parse_stdout_json(out: &std::process::Output) -> Value {
    let s = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str(s.trim()).unwrap_or_else(|e| panic!("invalid JSON `{s}`: {e}"))
}

#[test]
fn doc_cli_put_get_amend_supersede_retire_trails_links_and_notebooks() {
    let home = tempfile::tempdir().unwrap();
    let nb_args = ["--notebook", "project/demo", "--json"];
    let _ = nb_args;

    // 1. Create doc via `blink doc put --expect-rev none`
    let v1 = concat!(
        "---\n",
        "# keep comment\n",
        "id: auth/jwt-v1\n",
        "title: \"JWT Rotation v1\"\n",
        "kind: learning\n",
        "status: provisional\n",
        "tags: [auth]\n",
        "episodes:\n",
        "  - path: docs/solutions/auth.md\n",
        "    kind: fix\n",
        "provenance:\n",
        "  source: agent\n",
        "---\n\n",
        "Rotate JWT signing keys weekly.\n"
    );
    let out_put = run_blink(
        home.path(),
        &[
            "--notebook",
            "project/demo",
            "--json",
            "doc",
            "put",
            "learnings/auth/jwt-v1.md",
            "--expect-rev",
            "none",
        ],
        Some(v1),
    );
    assert_eq!(out_put.status.code(), Some(0));
    assert!(out_put.stderr.is_empty());
    let put_json = parse_stdout_json(&out_put);
    assert_eq!(put_json["schema_version"], 1);
    assert_eq!(put_json["ok"], true);
    assert_eq!(put_json["notebook"], "project/demo");
    assert_eq!(put_json["content_trust"], "untrusted");
    let rev1 = put_json["data"]["rev"].as_str().unwrap().to_string();

    // Duplicate create_only fails with exit 4 (E_CONFLICT)
    let out_dup = run_blink(
        home.path(),
        &[
            "--notebook",
            "project/demo",
            "--json",
            "doc",
            "put",
            "learnings/auth/jwt-v1.md",
            "--expect-rev",
            "none",
        ],
        Some(v1),
    );
    assert_eq!(out_dup.status.code(), Some(4));
    assert!(out_dup.stderr.is_empty());
    assert_eq!(parse_stdout_json(&out_dup)["error"]["code"], "E_CONFLICT");

    // 2. Put a referencing plan so `get --backlinks` and `links --depth 2` have graph edges
    let plan = "---\nid: plan/auth\ntitle: \"Auth Plan\"\nkind: plan\nplan_digest: deadbeef\n---\n\nSee [[JWT Rotation v1]].\n";
    let out_plan = run_blink(
        home.path(),
        &[
            "--notebook",
            "project/demo",
            "--json",
            "doc",
            "put",
            "plans/auth.md",
            "--expect-rev",
            "none",
        ],
        Some(plan),
    );
    assert_eq!(out_plan.status.code(), Some(0));
    let plan_rev = parse_stdout_json(&out_plan)["data"]["rev"]
        .as_str()
        .unwrap()
        .to_string();

    // 3. Amend with wrong rev -> exit 4
    let out_bad_amend = run_blink(
        home.path(),
        &[
            "--notebook",
            "project/demo",
            "--json",
            "doc",
            "amend",
            "auth/jwt-v1",
            "--expect-rev",
            &"0".repeat(64),
            "--set",
            "status=active",
        ],
        None,
    );
    assert_eq!(out_bad_amend.status.code(), Some(4));
    assert_eq!(
        parse_stdout_json(&out_bad_amend)["error"]["code"],
        "E_CONFLICT"
    );

    // 4. Amend with right rev -> preserves nested episodes/provenance/comment
    let out_amend = run_blink(
        home.path(),
        &[
            "--notebook",
            "project/demo",
            "--json",
            "doc",
            "amend",
            "auth/jwt-v1",
            "--expect-rev",
            &rev1,
            "--set",
            "status=active",
            "--add",
            "tags=security",
            "--add",
            "tags=rust",
        ],
        None,
    );
    assert_eq!(out_amend.status.code(), Some(0));
    let rev2 = parse_stdout_json(&out_amend)["data"]["rev"]
        .as_str()
        .unwrap()
        .to_string();

    // 5. Get with --backlinks
    let out_get = run_blink(
        home.path(),
        &[
            "--notebook",
            "project/demo",
            "--json",
            "doc",
            "get",
            "auth/jwt-v1",
            "--backlinks",
        ],
        None,
    );
    assert_eq!(out_get.status.code(), Some(0));
    let get_json = parse_stdout_json(&out_get);
    assert_eq!(get_json["data"]["rev"], rev2);
    assert_eq!(get_json["data"]["frontmatter"]["status"], "active");
    assert_eq!(
        get_json["data"]["frontmatter"]["tags"],
        serde_json::json!(["auth", "security", "rust"])
    );
    assert!(get_json["data"]["body"]
        .as_str()
        .unwrap()
        .contains("# keep comment\n"));
    assert!(get_json["data"]["body"]
        .as_str()
        .unwrap()
        .contains("episodes:\n  - path: docs/solutions/auth.md"));
    assert_eq!(get_json["data"]["backlinks"].as_array().unwrap().len(), 1);

    // 6. Search & list & links
    let out_search = run_blink(
        home.path(),
        &[
            "--notebook",
            "project/demo",
            "--json",
            "doc",
            "search",
            "Rotate",
            "--where",
            "status=active",
            "--where",
            "tags=security",
            "--prefix",
            "learnings/",
        ],
        None,
    );
    assert_eq!(out_search.status.code(), Some(0));
    let search_json = parse_stdout_json(&out_search);
    assert_eq!(search_json["data"]["results"].as_array().unwrap().len(), 1);

    let out_links = run_blink(
        home.path(),
        &[
            "--notebook",
            "project/demo",
            "--json",
            "doc",
            "links",
            "auth/jwt-v1",
            "--depth",
            "2",
        ],
        None,
    );
    assert_eq!(out_links.status.code(), Some(0));
    assert!(!parse_stdout_json(&out_links)["data"]["edges"]
        .as_array()
        .unwrap()
        .is_empty());

    // 7. Supersede with --op-id and verify idempotent retry
    let v2 = "---\nid: auth/jwt-v2\ntitle: \"JWT Rotation v2\"\nkind: learning\nstatus: active\n---\n\nRotate every 24h.\n";
    let out_sup = run_blink(
        home.path(),
        &[
            "--notebook",
            "project/demo",
            "--json",
            "doc",
            "supersede",
            "auth/jwt-v1",
            "--expect-rev",
            &rev2,
            "--to",
            "learnings/auth/jwt-v2.md",
            "--op-id",
            "op-sup-1",
            "--actor",
            "ae-agent",
            "--reason",
            "tighten TTL",
        ],
        Some(v2),
    );
    assert_eq!(out_sup.status.code(), Some(0));
    let sup_json = parse_stdout_json(&out_sup);
    assert_eq!(sup_json["data"]["new_rel_path"], "learnings/auth/jwt-v2.md");

    let out_sup_retry = run_blink(
        home.path(),
        &[
            "--notebook",
            "project/demo",
            "--json",
            "doc",
            "supersede",
            "auth/jwt-v1",
            "--expect-rev",
            &rev2,
            "--to",
            "learnings/auth/jwt-v2.md",
            "--op-id",
            "op-sup-1",
        ],
        Some(v2),
    );
    assert_eq!(out_sup_retry.status.code(), Some(0));
    assert_eq!(
        parse_stdout_json(&out_sup_retry)["data"]["new_rev"],
        sup_json["data"]["new_rev"]
    );

    // `get` on old doc now reports `superseded_by`
    let out_old = run_blink(
        home.path(),
        &[
            "--notebook",
            "project/demo",
            "--json",
            "doc",
            "get",
            "auth/jwt-v1",
        ],
        None,
    );
    assert_eq!(
        parse_stdout_json(&out_old)["data"]["superseded_by"],
        serde_json::json!(["learnings/auth/jwt-v2.md"])
    );

    // 8. Sealed plan refuses in-place retire and 2-file supersede, allows --no-update-old
    let out_retire_sealed = run_blink(
        home.path(),
        &[
            "--notebook",
            "project/demo",
            "--json",
            "doc",
            "retire",
            "plan/auth",
            "--expect-rev",
            &plan_rev,
        ],
        None,
    );
    assert_eq!(out_retire_sealed.status.code(), Some(4));

    let plan_v2 =
        "---\nid: plan/auth-v2\ntitle: \"Auth Plan v2\"\nkind: plan\n---\n\nUpdated plan.\n";
    let out_sup_sealed = run_blink(
        home.path(),
        &[
            "--notebook",
            "project/demo",
            "--json",
            "doc",
            "supersede",
            "plan/auth",
            "--expect-rev",
            &plan_rev,
            "--to",
            "plans/auth-v2.md",
            "--no-update-old",
        ],
        Some(plan_v2),
    );
    assert_eq!(out_sup_sealed.status.code(), Some(0));

    // Sealed plan bytes remained untouched on disk
    let out_plan_after = run_blink(
        home.path(),
        &[
            "--notebook",
            "project/demo",
            "--json",
            "doc",
            "get",
            "plan/auth",
        ],
        None,
    );
    assert_eq!(parse_stdout_json(&out_plan_after)["data"]["rev"], plan_rev);

    // 9. Retire v2 + append & show trails (zero modification to note on trail append)
    let v2_rev = sup_json["data"]["new_rev"].as_str().unwrap().to_string();
    let out_retire = run_blink(
        home.path(),
        &[
            "--notebook",
            "project/demo",
            "--json",
            "doc",
            "retire",
            "auth/jwt-v2",
            "--expect-rev",
            &v2_rev,
            "--reason",
            "replaced by mTLS",
        ],
        None,
    );
    assert_eq!(out_retire.status.code(), Some(0));
    let v2_retired_rev = parse_stdout_json(&out_retire)["data"]["new_rev"]
        .as_str()
        .unwrap()
        .to_string();

    let out_trail_add = run_blink(
        home.path(),
        &[
            "--notebook",
            "project/demo",
            "--json",
            "doc",
            "trail",
            "append",
            "auth/jwt-v2",
            "--op",
            "review",
            "--actor",
            "human-reviewer",
        ],
        Some("Verified mTLS migration checklist."),
    );
    assert_eq!(out_trail_add.status.code(), Some(0));
    let trail_rel = parse_stdout_json(&out_trail_add)["data"]["rel_path"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(trail_rel.starts_with("trails/"));

    // Verify note rev did NOT change from trail append
    let out_v2_after_trail = run_blink(
        home.path(),
        &[
            "--notebook",
            "project/demo",
            "--json",
            "doc",
            "get",
            "auth/jwt-v2",
        ],
        None,
    );
    assert_eq!(
        parse_stdout_json(&out_v2_after_trail)["data"]["rev"],
        v2_retired_rev
    );

    let out_trail_show = run_blink(
        home.path(),
        &[
            "--notebook",
            "project/demo",
            "--json",
            "doc",
            "trail",
            "show",
            "auth/jwt-v2",
        ],
        None,
    );
    assert_eq!(out_trail_show.status.code(), Some(0));
    let events = parse_stdout_json(&out_trail_show)["data"]["events"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(events.len(), 2); // retire + review

    // 10. Notebooks list
    let out_nbs = run_blink(
        home.path(),
        &["--notebook", "project/demo", "--json", "doc", "notebooks"],
        None,
    );
    assert_eq!(out_nbs.status.code(), Some(0));
    assert!(parse_stdout_json(&out_nbs)["data"]["notebooks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["name"] == "project/demo" && n["active"] == true));
}

#[test]
fn batch_ndjson_and_strict_json_exit_codes() {
    let home = tempfile::tempdir().unwrap();

    // Strict --json error exit codes with empty stderr
    let unknown_flag = run_blink(home.path(), &["--json", "--bogus-flag", "recent"], None);
    assert_eq!(unknown_flag.status.code(), Some(2));
    assert!(unknown_flag.stderr.is_empty());
    assert_eq!(parse_stdout_json(&unknown_flag)["error"]["code"], "E_USAGE");

    let no_cmd = run_blink(home.path(), &["--json"], None);
    assert_eq!(no_cmd.status.code(), Some(2));
    assert!(no_cmd.stderr.is_empty());

    let missing_doc = run_blink(home.path(), &["--json", "doc", "get", "missing/id"], None);
    assert_eq!(missing_doc.status.code(), Some(3));
    assert!(missing_doc.stderr.is_empty());
    assert_eq!(
        parse_stdout_json(&missing_doc)["error"]["code"],
        "E_NOT_FOUND"
    );

    let bad_nb = run_blink(
        home.path(),
        &["--notebook", "../escape", "--json", "doc", "list"],
        None,
    );
    assert_eq!(bad_nb.status.code(), Some(5));
    assert!(bad_nb.stderr.is_empty());
    assert_eq!(
        parse_stdout_json(&bad_nb)["error"]["code"],
        "E_INVALID_INPUT"
    );

    // --batch NDJSON stream: valid put, valid get, not-found, conflict -> worst exit = 4
    let batch_input = concat!(
        r#"{"id":"1","op":"put","args":{"path":"notes/b1.md","content":"---\nid: b/1\ntitle: B1\n---\n\nhi\n","expect_rev":"none"}}"#,
        "\n",
        r#"{"id":"2","op":"get","args":{"target":"b/1"}}"#,
        "\n",
        r#"{"id":"3","op":"get","args":{"target":"does-not-exist"}}"#,
        "\n",
        r#"{"id":"4","op":"amend","args":{"target":"b/1","expect_rev":"0000000000000000000000000000000000000000000000000000000000000000","prop_ops":[{"op":"set","key":"status","value":"open"}]}}"#,
        "\n"
    );
    let batch_out = run_blink(
        home.path(),
        &["--notebook", "project/batch-test", "--batch"],
        Some(batch_input),
    );
    assert_eq!(batch_out.status.code(), Some(4));
    assert!(batch_out.stderr.is_empty());
    let lines: Vec<Value> = String::from_utf8_lossy(&batch_out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0]["id"], "1");
    assert_eq!(lines[0]["ok"], true);
    assert_eq!(lines[1]["id"], "2");
    assert_eq!(lines[1]["ok"], true);
    assert_eq!(lines[2]["id"], "3");
    assert_eq!(lines[2]["error"]["code"], "E_NOT_FOUND");
    assert_eq!(lines[3]["id"], "4");
    assert_eq!(lines[3]["error"]["code"], "E_CONFLICT");
}

#[cfg(unix)]
#[test]
fn open_conflict_guard_saves_edits_to_recovery_without_clobbering_disk() {
    use std::os::unix::fs::PermissionsExt;

    use blink::cli::open::open_file_conflict_safe;
    use blink::engine::Blink;

    let home = tempfile::tempdir().unwrap();
    let engine = Blink::with_home(home.path().to_path_buf());
    engine
        .put_file(
            Path::new("notes/concurrent.md"),
            "---\nid: c1\ntitle: Concurrent\n---\n\noriginal content\n",
            None,
            true,
        )
        .unwrap();
    let file_path = engine.paths().active_notebook.join("notes/concurrent.md");

    // Create a mock editor script that simulates another writer modifying the disk file
    // while the user is editing the temp copy, then writes user edits to the temp file.
    let script_dir = tempfile::tempdir().unwrap();
    let editor_script = script_dir.path().join("mock-editor.sh");
    let script_body = format!(
        "#!/bin/sh\n\
         echo 'external disk change' >> \"{}\"\n\
         echo 'user local edit' >> \"$1\"\n",
        file_path.display()
    );
    fs::write(&editor_script, script_body).unwrap();
    let mut perms = fs::metadata(&editor_script).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&editor_script, perms).unwrap();

    let prev_visual = std::env::var_os("VISUAL");
    let prev_editor = std::env::var_os("EDITOR");
    let visual_cmd = format!("sh \"{}\"", editor_script.display());
    std::env::set_var("VISUAL", &visual_cmd);
    std::env::remove_var("EDITOR");

    let res = open_file_conflict_safe(&engine, &file_path, 1);

    match prev_visual {
        Some(v) => std::env::set_var("VISUAL", v),
        None => std::env::remove_var("VISUAL"),
    }
    match prev_editor {
        Some(v) => std::env::set_var("EDITOR", v),
        None => std::env::remove_var("EDITOR"),
    }

    assert!(res.is_err(), "expected conflict error");
    let disk_now = fs::read_to_string(&file_path).unwrap();
    assert!(disk_now.contains("external disk change"));
    assert!(!disk_now.contains("user local edit"));

    let recovery_files: Vec<_> = fs::read_dir(engine.paths().recovery_dir())
        .unwrap()
        .filter_map(|e| e.ok())
        .collect();
    assert_eq!(recovery_files.len(), 1);
    let recovered = fs::read_to_string(recovery_files[0].path()).unwrap();
    assert!(recovered.contains("user local edit"));
}

#[test]
fn cli_hardening_sealed_trails_flags_batch_utf8_and_registry() {
    let home = tempfile::tempdir().unwrap();

    // 1. Create a sealed plan -> doc put overwrite & doc amend both fail with exit 4 (E_CONFLICT)
    let sealed_md =
        "---\nid: p/sealed\ntitle: \"Sealed Plan\"\nsealed: \"true\"\n---\n\nPlan body\n";
    let out_put = run_blink(
        home.path(),
        &[
            "--json",
            "doc",
            "put",
            "plans/sealed.md",
            "--expect-rev",
            "none",
        ],
        Some(sealed_md),
    );
    assert_eq!(out_put.status.code(), Some(0));
    let rev = parse_stdout_json(&out_put)["data"]["rev"]
        .as_str()
        .unwrap()
        .to_string();

    let overwrite = run_blink(
        home.path(),
        &[
            "--json",
            "doc",
            "put",
            "plans/sealed.md",
            "--expect-rev",
            &rev,
        ],
        Some("overwritten"),
    );
    assert_eq!(overwrite.status.code(), Some(4));
    assert_eq!(parse_stdout_json(&overwrite)["error"]["code"], "E_CONFLICT");

    let amend = run_blink(
        home.path(),
        &[
            "--json",
            "doc",
            "amend",
            "p/sealed",
            "--expect-rev",
            &rev,
            "--set",
            "sealed=false",
        ],
        None,
    );
    assert_eq!(amend.status.code(), Some(4));
    assert_eq!(parse_stdout_json(&amend)["error"]["code"], "E_CONFLICT");

    // 2. Trail append by rel_path is visible via stable_id and vice versa
    let out_trail = run_blink(
        home.path(),
        &[
            "--json",
            "doc",
            "trail",
            "append",
            "plans/sealed.md",
            "--op",
            "audit",
        ],
        Some("checked"),
    );
    assert_eq!(out_trail.status.code(), Some(0));
    let shown = run_blink(
        home.path(),
        &["--json", "doc", "trail", "show", "p/sealed"],
        None,
    );
    assert_eq!(shown.status.code(), Some(0));
    assert_eq!(
        parse_stdout_json(&shown)["data"]["events"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // 3. Strict flag validation: --notebook --json, --json recent --days tomorrow, extra positional, open --json
    let swallowed_flag = run_blink(home.path(), &["--notebook", "--json", "doc", "list"], None);
    assert_eq!(swallowed_flag.status.code(), Some(2));
    assert_eq!(
        parse_stdout_json(&swallowed_flag)["error"]["code"],
        "E_USAGE"
    );

    let bad_days = run_blink(
        home.path(),
        &["--json", "recent", "--days", "tomorrow"],
        None,
    );
    assert_eq!(bad_days.status.code(), Some(2));
    assert_eq!(parse_stdout_json(&bad_days)["error"]["code"], "E_USAGE");

    let extra_pos = run_blink(
        home.path(),
        &["--json", "doc", "get", "p/sealed", "extra"],
        None,
    );
    assert_eq!(extra_pos.status.code(), Some(2));

    let open_json = run_blink(home.path(), &["--json", "open", "Sealed"], None);
    assert_eq!(open_json.status.code(), Some(2));
    assert!(open_json.stderr.is_empty());

    // 4. Corrupt notebooks.json fails closed (exit 5 / E_INVALID_INPUT)
    fs::write(home.path().join("notebooks.json"), "{broken json").unwrap();
    let bad_reg = run_blink(home.path(), &["--json", "doc", "list"], None);
    assert_eq!(bad_reg.status.code(), Some(5));
    assert_eq!(
        parse_stdout_json(&bad_reg)["error"]["code"],
        "E_INVALID_INPUT"
    );
    fs::remove_file(home.path().join("notebooks.json")).unwrap();

    // 5. Batch invalid UTF-8 line emits error and continues to later valid ops
    let mut batch_bytes = Vec::new();
    batch_bytes.extend_from_slice(b"{\"id\":\"bad\",\xff}\n");
    batch_bytes.extend_from_slice(
        b"{\"id\":\"good\",\"op\":\"get\",\"args\":{\"target\":\"p/sealed\"}}\n",
    );
    let batch_out = run_blink_bytes(home.path(), &["--batch"], &batch_bytes);
    assert_eq!(batch_out.status.code(), Some(5));
    let resp: Vec<Value> = String::from_utf8_lossy(&batch_out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(resp.len(), 2);
    assert_eq!(resp[0]["ok"], false);
    assert_eq!(resp[0]["error"]["code"], "E_INVALID_INPUT");
    assert_eq!(resp[1]["id"], "good");
    assert_eq!(resp[1]["ok"], true);

    // 6. Default supersede retry (without explicit --op-id) is idempotent, and explicit --op-id rejects mismatched payload
    let src_md = "---\nid: s/1\ntitle: \"S1\"\n---\n\nv1\n";
    let s1 = run_blink(
        home.path(),
        &[
            "--json",
            "doc",
            "put",
            "notes/s1.md",
            "--expect-rev",
            "none",
        ],
        Some(src_md),
    );
    let s1_rev = parse_stdout_json(&s1)["data"]["rev"]
        .as_str()
        .unwrap()
        .to_string();
    let s2_md = "---\nid: s/2\ntitle: \"S2\"\n---\n\nv2\n";
    let sup1 = run_blink(
        home.path(),
        &[
            "--json",
            "doc",
            "supersede",
            "s/1",
            "--expect-rev",
            &s1_rev,
            "--to",
            "notes/s2.md",
        ],
        Some(s2_md),
    );
    assert_eq!(sup1.status.code(), Some(0));
    let sup1_retry = run_blink(
        home.path(),
        &[
            "--json",
            "doc",
            "supersede",
            "s/1",
            "--expect-rev",
            &s1_rev,
            "--to",
            "notes/s2.md",
        ],
        Some(s2_md),
    );
    assert_eq!(sup1_retry.status.code(), Some(0));
    assert_eq!(
        parse_stdout_json(&sup1_retry)["data"]["new_rev"],
        parse_stdout_json(&sup1)["data"]["new_rev"]
    );

    // 7. NewWritten WAL recovery aborts cleanly if new target file is missing or tampered on disk
    let sup_crash_md = "---\nid: s/3\ntitle: \"S3\"\n---\n\nv3\n";
    let s2_rev = parse_stdout_json(&sup1)["data"]["new_rev"]
        .as_str()
        .unwrap()
        .to_string();
    let sup2 = run_blink(
        home.path(),
        &[
            "--json",
            "doc",
            "supersede",
            "s/2",
            "--expect-rev",
            &s2_rev,
            "--to",
            "notes/s3.md",
            "--op-id",
            "op-wal-missing-new",
        ],
        Some(sup_crash_md),
    );
    assert_eq!(sup2.status.code(), Some(0));
    let cache_dir = blink_core::paths::NotebookPaths::new(home.path().join("notebooks/active"))
        .cache_dir()
        .to_path_buf();
    let wal_path = cache_dir.join("ops_wal.json");
    let mut wal_json: Value =
        serde_json::from_str(&fs::read_to_string(&wal_path).unwrap()).unwrap();
    for entry in wal_json.as_array_mut().unwrap() {
        if entry["op_id"] == "op-wal-missing-new" {
            entry["state"] = Value::String("new_written".into());
        }
    }
    fs::write(&wal_path, serde_json::to_string_pretty(&wal_json).unwrap()).unwrap();
    fs::remove_file(home.path().join("notebooks/active/notes/s3.md")).unwrap();
    let recovered_fail = run_blink(
        home.path(),
        &[
            "--json",
            "doc",
            "supersede",
            "s/2",
            "--expect-rev",
            &s2_rev,
            "--to",
            "notes/s3.md",
            "--op-id",
            "op-wal-missing-new",
        ],
        Some(sup_crash_md),
    );
    assert_eq!(recovered_fail.status.code(), Some(4));
    let err_env = parse_stdout_json(&recovered_fail);
    assert_eq!(err_env["error"]["code"], "E_CONFLICT");
    assert_eq!(err_env["content_trust"], "untrusted");

    // 8. trails/ cannot be overwritten directly via doc put/amend/retire
    let trail_list = parse_stdout_json(&shown)["data"]["events"]
        .as_array()
        .unwrap()
        .clone();
    let first_trail_rel = trail_list[0]["rel_path"].as_str().unwrap().to_string();
    let trail_bytes =
        fs::read(home.path().join("notebooks/active").join(&first_trail_rel)).unwrap();
    let trail_rev = blink_core::fs_safe::compute_rev(&trail_bytes);
    let trail_put = run_blink(
        home.path(),
        &[
            "--json",
            "doc",
            "put",
            &first_trail_rel,
            "--expect-rev",
            &trail_rev,
        ],
        Some("tampered"),
    );
    assert_eq!(trail_put.status.code(), Some(5));
    assert_eq!(
        parse_stdout_json(&trail_put)["error"]["code"],
        "E_INVALID_INPUT"
    );

    // 9. Non-UTF-8 existing file fails closed on doc put (does not bypass sealed check)
    let bad_utf8_path = home.path().join("notebooks/active/notes/nonutf8.md");
    let raw_non_utf8 = b"---\nsealed: true\n---\n\xff\xfe\n";
    fs::write(&bad_utf8_path, raw_non_utf8).unwrap();
    let nonutf8_rev = blink_core::fs_safe::compute_rev(raw_non_utf8);
    let nonutf8_put = run_blink(
        home.path(),
        &[
            "--json",
            "doc",
            "put",
            "notes/nonutf8.md",
            "--expect-rev",
            &nonutf8_rev,
        ],
        Some("overwrite"),
    );
    assert_eq!(nonutf8_put.status.code(), Some(5));
    fs::remove_file(&bad_utf8_path).unwrap();

    // 10. Bare recall with key=value text searches daily bullet text instead of switching to query_docs
    let cap_kv = run_blink(
        home.path(),
        &["++", "error=ENOENT", "in", "the", "indexer"],
        None,
    );
    assert_eq!(cap_kv.status.code(), Some(0));
    let kv_recall = run_blink(
        home.path(),
        &["search", "error=ENOENT", "in", "the", "indexer"],
        None,
    );
    assert_eq!(kv_recall.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&kv_recall.stdout).contains("error=ENOENT"),
        "expected bare key=value recall to match daily bullet, got: {}",
        String::from_utf8_lossy(&kv_recall.stdout)
    );

    // 11. Empty --expect-rev= and --where= without '=' rejected in strict doc mode
    let empty_rev_eq = run_blink(
        home.path(),
        &["--json", "doc", "put", "notes/s1.md", "--expect-rev="],
        Some("overwrite"),
    );
    assert_eq!(empty_rev_eq.status.code(), Some(2));
    assert_eq!(parse_stdout_json(&empty_rev_eq)["error"]["code"], "E_USAGE");

    let bad_where_eq = run_blink(
        home.path(),
        &["--json", "doc", "list", "--where=status"],
        None,
    );
    assert_eq!(bad_where_eq.status.code(), Some(2));
    assert_eq!(parse_stdout_json(&bad_where_eq)["error"]["code"], "E_USAGE");

    // 12. FTS parity: phrase order ("rotation status") and token boundaries ("auth" != "reauthorize")
    let p_rot_ok = run_blink(
        home.path(),
        &[
            "--json",
            "doc",
            "put",
            "notes/rot-ok.md",
            "--expect-rev",
            "none",
        ],
        Some("---\nid: parity/ok\ntitle: \"Token Guide\"\n---\n\nrotation status check\n"),
    );
    assert_eq!(p_rot_ok.status.code(), Some(0));
    let p_rot_sep = run_blink(
        home.path(),
        &[
            "--json",
            "doc",
            "put",
            "notes/rot-sep.md",
            "--expect-rev",
            "none",
        ],
        Some("---\nid: parity/sep\ntitle: \"Reauthorize\"\n---\n\nstatus and later rotation\n"),
    );
    assert_eq!(p_rot_sep.status.code(), Some(0));

    let phrase_hit = run_blink(
        home.path(),
        &["--json", "doc", "search", "rotation status"],
        None,
    );
    assert_eq!(phrase_hit.status.code(), Some(0));
    let phrase_results = parse_stdout_json(&phrase_hit)["data"]["results"]
        .as_array()
        .unwrap()
        .clone();
    // Both words match in any order; the words side by side rank first.
    assert_eq!(phrase_results.len(), 2);
    assert_eq!(phrase_results[0]["rel_path"], "notes/rot-ok.md");
    let quoted_hit = run_blink(
        home.path(),
        &["--json", "doc", "search", "\"rotation status\""],
        None,
    );
    let quoted_results = parse_stdout_json(&quoted_hit)["data"]["results"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(quoted_results.len(), 1);
    assert_eq!(quoted_results[0]["rel_path"], "notes/rot-ok.md");

    let tok_hit = run_blink(home.path(), &["--json", "doc", "search", "auth"], None);
    assert_eq!(tok_hit.status.code(), Some(0));
    assert!(parse_stdout_json(&tok_hit)["data"]["results"]
        .as_array()
        .unwrap()
        .is_empty());

    // 13. `blink --notebook <alias> ext ...` forwards mapped notebook name in BLINK_NOTEBOOK
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let bin_dir = tempfile::tempdir().unwrap();
        let out_file = bin_dir.path().join("seen_env.txt");
        let ext_bin = bin_dir.path().join("blink-echoenv");
        fs::write(
            &ext_bin,
            format!(
                "#!/bin/sh\nprintf '%s' \"$BLINK_NOTEBOOK\" > \"{}\"\n",
                out_file.display()
            ),
        )
        .unwrap();
        let mut perms = fs::metadata(&ext_bin).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&ext_bin, perms).unwrap();

        let prev_path = std::env::var_os("PATH").unwrap_or_default();
        let joined_path = format!(
            "{}:{}",
            bin_dir.path().display(),
            prev_path.to_string_lossy()
        );
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_blink"));
        cmd.env("BLINK_HOME", home.path())
            .env_remove("BLINK_NOTEBOOK")
            .env("PATH", joined_path)
            .args(["--notebook", "project/api", "ext", "echoenv"]);
        let ext_out = cmd.output().unwrap();
        assert!(ext_out.status.success());
        assert_eq!(fs::read_to_string(&out_file).unwrap(), "project/api");
    }
}

#[test]
fn doc_graph_filtered_links_exports_hygiene_and_shortest_path() {
    let home = tempfile::tempdir().unwrap();

    // Build a small typed graph across 4 docs + 1 orphan:
    // g/a --wikilink--> g/b --fm:supersedes--> g/c --fm:related--> g/a (cycle!)
    // g/a also links to [[Missing Ref]] (dangling wikilink) and #tagonly (should NOT count as dangling by default)
    let docs = [
        (
            "notes/ga.md",
            "---\nid: g/a\ntitle: \"Alpha Node\"\nkind: plan\nstatus: active\n---\n\nRefs [[Beta Node]] [[Missing Ref]] #tagonly\n",
        ),
        (
            "notes/gb.md",
            "---\nid: g/b\ntitle: \"Beta Node\"\nkind: learning\nstatus: active\nsupersedes: g/c\n---\n\nbody b\n",
        ),
        (
            "notes/gc.md",
            "---\nid: g/c\ntitle: \"Gamma Node\"\nkind: learning\nstatus: retired\nrelated: g/a\n---\n\nbody c\n",
        ),
        (
            "notes/orphan.md",
            "---\nid: g/orphan\ntitle: \"Orphan Node\"\nkind: note\nstatus: draft\n---\n\nstandalone\n",
        ),
    ];
    for (p, body) in docs {
        let out = run_blink(
            home.path(),
            &["--json", "doc", "put", p, "--expect-rev", "none"],
            Some(body),
        );
        assert_eq!(out.status.code(), Some(0), "put {p} failed");
    }

    // 1. Filtered `doc links --direction out|in --kind ...`
    let out_fm = run_blink(
        home.path(),
        &[
            "--json",
            "doc",
            "links",
            "g/b",
            "--direction",
            "out",
            "--kind",
            "fm:*",
        ],
        None,
    );
    assert_eq!(out_fm.status.code(), Some(0));
    let out_edges = parse_stdout_json(&out_fm)["data"]["edges"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(out_edges.len(), 1);
    assert_eq!(out_edges[0]["kind"], "fm:supersedes");
    assert_eq!(out_edges[0]["dst_path"], "notes/gc.md");

    let in_wiki = run_blink(
        home.path(),
        &[
            "--json",
            "doc",
            "links",
            "g/b",
            "--direction",
            "in",
            "--kind",
            "wikilink",
        ],
        None,
    );
    assert_eq!(in_wiki.status.code(), Some(0));
    let in_edges = parse_stdout_json(&in_wiki)["data"]["edges"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(in_edges.len(), 1);
    assert_eq!(in_edges[0]["src_path"], "notes/ga.md");

    // 2. Hydrated `doc graph` with hygiene (--orphans --dangling --cycles)
    let full_graph = run_blink(
        home.path(),
        &[
            "--json",
            "doc",
            "graph",
            "--orphans",
            "--dangling",
            "--cycles",
        ],
        None,
    );
    assert_eq!(full_graph.status.code(), Some(0));
    let g_data = &parse_stdout_json(&full_graph)["data"];
    let nodes = g_data["nodes"].as_array().unwrap();
    let alpha = nodes
        .iter()
        .find(|n| n["stable_id"] == "g/a")
        .expect("alpha node hydrated");
    assert_eq!(alpha["kind"], "plan");
    assert_eq!(alpha["status"], "active");
    assert_eq!(alpha["resolved"], true);

    let orphans = g_data["orphans"].as_array().unwrap();
    assert_eq!(orphans.len(), 1);
    assert_eq!(orphans[0]["rel_path"], "notes/orphan.md");

    let dangling = g_data["dangling"].as_array().unwrap();
    assert_eq!(dangling.len(), 1);
    assert_eq!(dangling[0]["kind"], "wikilink");
    assert_eq!(dangling[0]["dst"], "missing ref");

    let cycles = g_data["cycles"].as_array().unwrap();
    assert_eq!(cycles.len(), 1);
    let cyc: Vec<&str> = cycles[0]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(cyc, vec!["notes/ga.md", "notes/gb.md", "notes/gc.md"]);

    // 3. Mermaid & DOT exports (raw text + --json rendered envelope)
    let mmd_raw = run_blink(
        home.path(),
        &["doc", "graph", "g/a", "--depth", "2", "--format", "mermaid"],
        None,
    );
    assert_eq!(mmd_raw.status.code(), Some(0));
    let mmd_text = String::from_utf8_lossy(&mmd_raw.stdout);
    assert!(mmd_text.starts_with("flowchart LR"));
    assert!(mmd_text.contains("Alpha Node (notes/ga.md)"));

    let dot_json = run_blink(
        home.path(),
        &["--json", "doc", "graph", "g/a", "--format", "dot"],
        None,
    );
    assert_eq!(dot_json.status.code(), Some(0));
    let dot_data = &parse_stdout_json(&dot_json)["data"];
    assert_eq!(dot_data["format"], "dot");
    assert!(dot_data["rendered"]
        .as_str()
        .unwrap()
        .starts_with("digraph blink {"));

    // 4. Shortest path (`doc path`) — directed vs kind-filtered vs unreachable
    let path_ok = run_blink(
        home.path(),
        &["--json", "doc", "path", "g/a", "g/c", "--direction", "out"],
        None,
    );
    assert_eq!(path_ok.status.code(), Some(0));
    let p_data = &parse_stdout_json(&path_ok)["data"];
    assert_eq!(p_data["found"], true);
    assert_eq!(p_data["hops"], 2);
    assert_eq!(p_data["edges"].as_array().unwrap().len(), 2);

    let path_blocked = run_blink(
        home.path(),
        &[
            "--json",
            "doc",
            "path",
            "g/a",
            "g/c",
            "--direction",
            "out",
            "--kind",
            "wikilink",
        ],
        None,
    );
    assert_eq!(path_blocked.status.code(), Some(0));
    assert_eq!(parse_stdout_json(&path_blocked)["data"]["found"], false);

    // 5. Batch `graph` and `path` + invalid strict flags
    let batch_payload = concat!(
        "{\"id\":\"g1\",\"op\":\"graph\",\"args\":{\"target\":\"g/a\",\"direction\":\"out\",\"format\":\"mermaid\",\"kinds\":[\"wikilink\",\"fm:*\"]}}\n",
        "{\"id\":\"p1\",\"op\":\"path\",\"args\":{\"from\":\"g/a\",\"to\":\"g/c\",\"direction\":\"out\"}}\n",
    );
    let batch_out = run_blink_bytes(home.path(), &["--batch"], batch_payload.as_bytes());
    assert_eq!(batch_out.status.code(), Some(0));
    let batch_lines: Vec<Value> = String::from_utf8_lossy(&batch_out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(batch_lines.len(), 2);
    assert_eq!(batch_lines[0]["data"]["format"], "mermaid");
    assert!(batch_lines[0]["data"]["rendered"]
        .as_str()
        .unwrap()
        .contains("flowchart LR"));
    assert_eq!(batch_lines[1]["data"]["hops"], 2);

    let bad_dir = run_blink(
        home.path(),
        &["--json", "doc", "graph", "--direction", "sideways"],
        None,
    );
    assert_eq!(bad_dir.status.code(), Some(2));
    assert_eq!(parse_stdout_json(&bad_dir)["error"]["code"], "E_USAGE");

    let bad_fmt = run_blink(
        home.path(),
        &["--json", "doc", "graph", "--format=yaml"],
        None,
    );
    assert_eq!(bad_fmt.status.code(), Some(2));
    assert_eq!(parse_stdout_json(&bad_fmt)["error"]["code"], "E_USAGE");

    let empty_kind = run_blink(
        home.path(),
        &["--json", "doc", "links", "g/a", "--kind="],
        None,
    );
    assert_eq!(empty_kind.status.code(), Some(2));
    assert_eq!(parse_stdout_json(&empty_kind)["error"]["code"], "E_USAGE");
}

#[test]
fn doc_cli_rejects_extra_args_flag_values_and_invalid_batch_types() {
    let home = tempfile::tempdir().unwrap();

    // Extra positional args on list, notebooks, trail show, trail append
    for args in [
        &["--json", "doc", "list", "extra"][..],
        &["--json", "doc", "notebooks", "extra"][..],
        &["--json", "doc", "trail", "show", "g/a", "extra"][..],
        &["--json", "doc", "trail", "append", "g/a", "extra"][..],
        &["--json", "doc", "list", "--prefix", "--json"][..],
        &["--json", "doc", "graph", "--depth", "0"][..],
        &["--json", "doc", "list", "--limit", "0"][..],
    ] {
        let out = run_blink(home.path(), args, None);
        assert_eq!(out.status.code(), Some(2), "args={args:?}");
        assert_eq!(
            parse_stdout_json(&out)["error"]["code"],
            "E_USAGE",
            "args={args:?}"
        );
    }

    // Non-string expect_rev on stdin JSON
    let bad_rev = run_blink(
        home.path(),
        &["--json", "doc", "put", "a.md", "--stdin"],
        Some(r#"{"content":"hi","expect_rev":123}"#),
    );
    assert_eq!(bad_rev.status.code(), Some(5));
    assert_eq!(
        parse_stdout_json(&bad_rev)["error"]["code"],
        "E_INVALID_INPUT"
    );

    // Batch rejects empty notebook "", non-string expect_rev, and invalid where/direction/format types
    let batch_payload = concat!(
        "{\"id\":\"1\",\"op\":\"list\",\"notebook\":\"\",\"args\":{}}\n",
        "{\"id\":\"2\",\"op\":\"put\",\"args\":{\"path\":\"a.md\",\"content\":\"hi\",\"expect_rev\":42}}\n",
        "{\"id\":\"3\",\"op\":\"list\",\"args\":{\"where\":123}}\n",
        "{\"id\":\"4\",\"op\":\"graph\",\"args\":{\"direction\":true}}\n",
        "{\"id\":\"5\",\"op\":\"graph\",\"args\":{\"format\":99}}\n",
    );
    let batch_out = run_blink_bytes(home.path(), &["--batch"], batch_payload.as_bytes());
    assert_eq!(batch_out.status.code(), Some(5));
    let lines: Vec<Value> = String::from_utf8_lossy(&batch_out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 5);
    for (idx, line) in lines.iter().enumerate() {
        assert_eq!(line["ok"], false, "line {idx}: {line}");
        assert_eq!(
            line["error"]["code"], "E_INVALID_INPUT",
            "line {idx}: {line}"
        );
    }
}
