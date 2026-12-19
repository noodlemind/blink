use std::collections::HashMap;
use std::io::{self, BufRead, Read};
use std::path::{Path, PathBuf};

use blink_core::fs_safe::MAX_NOTE_BYTES;
use blink_core::{CoreError, PropOp, YamlValue};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::adapters::doc_graph::{render_dot, render_mermaid};
use crate::adapters::trail::TrailEventInput;
use crate::engine::{Blink, GraphDirection, GraphFormat, GraphQueryOptions, SupersedeRequest};

use super::app::CliOptions;
use super::io::is_stdin_tty;

#[derive(Debug)]
pub struct CliError(Box<CliErrorInner>);

#[derive(Debug)]
struct CliErrorInner {
    code: &'static str,
    exit_code: i32,
    message: String,
    command: String,
    notebook: String,
    json_emitted: bool,
    data: Option<Value>,
}

impl CliError {
    fn new(
        code: &'static str,
        exit_code: i32,
        message: String,
        command: &str,
        notebook: &str,
        data: Option<Value>,
    ) -> Self {
        Self(Box::new(CliErrorInner {
            code,
            exit_code,
            message,
            command: command.to_string(),
            notebook: notebook.to_string(),
            json_emitted: false,
            data,
        }))
    }

    pub fn exit_code(&self) -> i32 {
        self.0.exit_code
    }

    pub fn message(&self) -> &str {
        &self.0.message
    }

    pub fn json_emitted(&self) -> bool {
        self.0.json_emitted
    }
}

impl std::fmt::Display for CliError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0.message)
    }
}

impl std::error::Error for CliError {}

impl CliError {
    pub fn usage(command: &str, notebook: &str, msg: impl Into<String>) -> Self {
        Self::new("E_USAGE", 2, msg.into(), command, notebook, None)
    }

    pub fn not_found(command: &str, notebook: &str, msg: impl Into<String>) -> Self {
        Self::new("E_NOT_FOUND", 3, msg.into(), command, notebook, None)
    }

    pub fn conflict(command: &str, notebook: &str, msg: impl Into<String>) -> Self {
        Self::new("E_CONFLICT", 4, msg.into(), command, notebook, None)
    }

    pub fn invalid_input(command: &str, notebook: &str, msg: impl Into<String>) -> Self {
        Self::new("E_INVALID_INPUT", 5, msg.into(), command, notebook, None)
    }

    pub fn ambiguous(
        command: &str,
        notebook: &str,
        msg: impl Into<String>,
        data: Option<Value>,
    ) -> Self {
        Self::new("E_AMBIGUOUS", 6, msg.into(), command, notebook, data)
    }

    pub fn io(command: &str, notebook: &str, msg: impl Into<String>) -> Self {
        Self::new("E_IO", 1, msg.into(), command, notebook, None)
    }

    pub fn from_core(command: &str, notebook: &str, err: &CoreError) -> Self {
        match err {
            CoreError::InvalidInput(m) => Self::invalid_input(command, notebook, m.clone()),
            CoreError::NotFound(m) => Self::not_found(command, notebook, m.clone()),
            CoreError::Conflict(m) => Self::conflict(command, notebook, m.clone()),
            CoreError::Io(e) => Self::io(command, notebook, e.to_string()),
        }
    }

    pub fn from_boxed(command: &str, notebook: &str, err: Box<dyn std::error::Error>) -> Self {
        if let Some(core) = err.downcast_ref::<CoreError>() {
            return Self::from_core(command, notebook, core);
        }
        if let Some(io_err) = err.downcast_ref::<io::Error>() {
            return match io_err.kind() {
                io::ErrorKind::InvalidInput => {
                    Self::invalid_input(command, notebook, io_err.to_string())
                }
                io::ErrorKind::NotFound => Self::not_found(command, notebook, io_err.to_string()),
                io::ErrorKind::AlreadyExists => {
                    Self::conflict(command, notebook, io_err.to_string())
                }
                _ => Self::io(command, notebook, io_err.to_string()),
            };
        }
        let msg = err.to_string();
        if msg.starts_with("invalid input:") {
            Self::invalid_input(command, notebook, msg)
        } else if msg.starts_with("not found:") {
            Self::not_found(command, notebook, msg)
        } else if msg.starts_with("conflict:") {
            Self::conflict(command, notebook, msg)
        } else {
            Self::io(command, notebook, msg)
        }
    }
}

#[derive(Serialize)]
struct OkEnvelope<'a> {
    schema_version: u32,
    ok: bool,
    command: &'a str,
    notebook: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<&'a Value>,
    content_trust: &'static str,
    data: Value,
}

#[derive(Serialize)]
struct ErrDetail<'a> {
    code: &'a str,
    message: &'a str,
}

#[derive(Serialize)]
struct ErrEnvelope<'a> {
    schema_version: u32,
    ok: bool,
    command: &'a str,
    notebook: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<&'a Value>,
    content_trust: &'static str,
    error: ErrDetail<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<&'a Value>,
}

pub fn format_json_ok(command: &str, notebook: &str, id: Option<&Value>, data: Value) -> String {
    serde_json::to_string(&OkEnvelope {
        schema_version: 1,
        ok: true,
        command,
        notebook,
        id,
        content_trust: "untrusted",
        data,
    })
    .unwrap_or_default()
}

pub fn format_json_err(err: &CliError, id: Option<&Value>) -> String {
    serde_json::to_string(&ErrEnvelope {
        schema_version: 1,
        ok: false,
        command: &err.0.command,
        notebook: &err.0.notebook,
        id,
        content_trust: "untrusted",
        error: ErrDetail {
            code: err.0.code,
            message: &err.0.message,
        },
        data: err.0.data.as_ref(),
    })
    .unwrap_or_default()
}

pub fn emit_json_ok(command: &str, notebook: &str, id: Option<&Value>, data: Value) {
    println!("{}", format_json_ok(command, notebook, id, data));
}

pub fn run_doc_command(engine: &Blink, args: &[String], opts: &CliOptions) -> Result<(), CliError> {
    let nb = engine.paths().notebook_name.as_str();
    let Some(sub) = args.first().map(String::as_str) else {
        return Err(CliError::usage(
            "doc",
            nb,
            "missing subcommand: expected one of put|get|amend|supersede|retire|list|search|links|graph|path|trail|notebooks|batch",
        ));
    };
    let rest = &args[1..];

    match sub {
        "put" => {
            let cmd = "doc.put";
            if rest.len() > 1 {
                return Err(CliError::usage(
                    cmd,
                    nb,
                    "unexpected extra arguments: usage: blink doc put <path> [--expect-rev <rev|none>]",
                ));
            }
            let target_path = rest.first().ok_or_else(|| {
                CliError::usage(
                    cmd,
                    nb,
                    "usage: blink doc put <path> [--expect-rev <rev|none>]",
                )
            })?;
            let (content, expect_rev, create_only) = if opts.stdin_json {
                let raw = read_stdin_string(cmd, nb)?;
                let v: Value = serde_json::from_str(&raw).map_err(|e| {
                    CliError::invalid_input(cmd, nb, format!("invalid stdin JSON: {e}"))
                })?;
                let content = v
                    .get("content")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        CliError::invalid_input(
                            cmd,
                            nb,
                            "stdin JSON requires string field `content`",
                        )
                    })?
                    .to_string();
                let json_rev = parse_optional_json_str(&v, "expect_rev", cmd, nb)?;
                let json_create = v
                    .get("create_only")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let (exp, create) = resolve_put_rev(
                    cmd,
                    nb,
                    opts.expect_rev.as_deref(),
                    json_rev.as_deref(),
                    json_create,
                )?;
                (content, exp, create)
            } else {
                let content = read_stdin_string(cmd, nb)?;
                let (exp, create) =
                    resolve_put_rev(cmd, nb, opts.expect_rev.as_deref(), None, false)?;
                (content, exp, create)
            };

            let receipt = engine
                .put_file(
                    Path::new(target_path),
                    &content,
                    expect_rev.as_deref(),
                    create_only,
                )
                .map_err(|e| CliError::from_core(cmd, nb, &e))?;
            let rel_path = engine
                .substrate()
                .paths()
                .rel_path(&receipt.path)
                .unwrap_or_else(|_| target_path.clone());
            let data = json!({
                "path": receipt.path,
                "rel_path": rel_path,
                "stable_id": receipt.stable_id,
                "docid": receipt.new_docid,
                "prev_rev": receipt.prev_rev,
                "rev": receipt.new_rev,
            });
            if opts.json {
                emit_json_ok(cmd, nb, None, data);
            } else if !opts.quiet {
                println!(
                    "✓ {} ({})",
                    rel_path,
                    receipt.new_rev.as_deref().unwrap_or("")
                );
            }
            Ok(())
        }
        "get" => {
            let cmd = "doc.get";
            if rest.len() > 1 {
                return Err(CliError::usage(
                    cmd,
                    nb,
                    "unexpected extra arguments: usage: blink doc get <path|id|#docid> [--backlinks]",
                ));
            }
            let target = rest.first().ok_or_else(|| {
                CliError::usage(
                    cmd,
                    nb,
                    "usage: blink doc get <path|id|#docid> [--backlinks]",
                )
            })?;
            let view = engine
                .get_doc(target, opts.backlinks)
                .map_err(|e| CliError::from_boxed(cmd, nb, e))?;
            let data =
                serde_json::to_value(&view).map_err(|e| CliError::io(cmd, nb, e.to_string()))?;
            if opts.json {
                emit_json_ok(cmd, nb, None, data);
            } else {
                println!("{} ({})", view.rel_path, view.rev);
                println!("{}", view.body);
            }
            Ok(())
        }
        "amend" => {
            let cmd = "doc.amend";
            if rest.len() > 1 {
                return Err(CliError::usage(
                    cmd,
                    nb,
                    "unexpected extra arguments: usage: blink doc amend <path|id> --expect-rev <rev>",
                ));
            }
            let target = rest.first().ok_or_else(|| {
                CliError::usage(
                    cmd,
                    nb,
                    "usage: blink doc amend <path|id> --expect-rev <rev> [--set k=v] [--add k=v] [--remove k=v] [--unset k]",
                )
            })?;
            let mut prop_ops = parse_cli_prop_ops(cmd, nb, opts)?;
            let (expect_rev, replace_body) = if opts.stdin_json {
                let raw = read_stdin_string(cmd, nb)?;
                let v: Value = serde_json::from_str(&raw).map_err(|e| {
                    CliError::invalid_input(cmd, nb, format!("invalid stdin JSON: {e}"))
                })?;
                if let Some(ops_val) = v.get("prop_ops") {
                    let parsed = parse_json_prop_ops(cmd, nb, ops_val)?;
                    prop_ops.extend(parsed);
                }
                let json_rev = parse_optional_json_str(&v, "expect_rev", cmd, nb)?;
                let rev =
                    merge_required_rev(cmd, nb, opts.expect_rev.as_deref(), json_rev.as_deref())?;
                let body = v
                    .get("replace_body")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                (rev, body)
            } else {
                let rev = merge_required_rev(cmd, nb, opts.expect_rev.as_deref(), None)?;
                (rev, None)
            };

            if prop_ops.is_empty() && replace_body.is_none() {
                return Err(CliError::invalid_input(
                    cmd,
                    nb,
                    "amend requires at least one property operation or replace_body",
                ));
            }
            let receipt = engine
                .amend_file(target, &expect_rev, prop_ops, replace_body)
                .map_err(|e| CliError::from_core(cmd, nb, &e))?;
            let rel_path = engine
                .substrate()
                .paths()
                .rel_path(&receipt.path)
                .unwrap_or_else(|_| receipt.path.to_string_lossy().into_owned());
            let data = json!({
                "path": receipt.path,
                "rel_path": rel_path,
                "stable_id": receipt.stable_id,
                "prev_rev": receipt.prev_rev,
                "rev": receipt.new_rev,
            });
            if opts.json {
                emit_json_ok(cmd, nb, None, data);
            } else if !opts.quiet {
                println!(
                    "✓ amended {} ({})",
                    rel_path,
                    receipt.new_rev.as_deref().unwrap_or("")
                );
            }
            Ok(())
        }
        "supersede" => {
            let cmd = "doc.supersede";
            if rest.len() > 1 {
                return Err(CliError::usage(
                    cmd,
                    nb,
                    "unexpected extra arguments: usage: blink doc supersede <old_target> --expect-rev <rev> --to <new_path>",
                ));
            }
            let old_target = rest.first().ok_or_else(|| {
                CliError::usage(
                    cmd,
                    nb,
                    "usage: blink doc supersede <old_target> --expect-rev <rev> --to <new_path>",
                )
            })?;

            let req = if opts.stdin_json {
                let raw = read_stdin_string(cmd, nb)?;
                let v: Value = serde_json::from_str(&raw).map_err(|e| {
                    CliError::invalid_input(cmd, nb, format!("invalid stdin JSON: {e}"))
                })?;
                let json_rev = parse_optional_json_str(&v, "expect_rev", cmd, nb)?;
                let expect_rev =
                    merge_required_rev(cmd, nb, opts.expect_rev.as_deref(), json_rev.as_deref())?;
                let new_path = opts
                    .to
                    .clone()
                    .or_else(|| v.get("new_path").and_then(Value::as_str).map(PathBuf::from))
                    .ok_or_else(|| {
                        CliError::usage(cmd, nb, "missing --to <new_path> or `new_path`")
                    })?;
                let new_content = v
                    .get("new_content")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        CliError::invalid_input(cmd, nb, "stdin JSON requires `new_content`")
                    })?
                    .to_string();
                let update_old = if opts.no_update_old {
                    false
                } else {
                    v.get("update_old").and_then(Value::as_bool).unwrap_or(true)
                };
                SupersedeRequest {
                    old_target: old_target.clone(),
                    expect_rev,
                    new_path,
                    new_content,
                    update_old,
                    op_id: opts
                        .op_id
                        .clone()
                        .or_else(|| v.get("op_id").and_then(Value::as_str).map(str::to_string)),
                    actor: opts
                        .actor
                        .clone()
                        .or_else(|| v.get("actor").and_then(Value::as_str).map(str::to_string)),
                    reason: opts
                        .reason
                        .clone()
                        .or_else(|| v.get("reason").and_then(Value::as_str).map(str::to_string)),
                }
            } else {
                let expect_rev = merge_required_rev(cmd, nb, opts.expect_rev.as_deref(), None)?;
                let new_path = opts
                    .to
                    .clone()
                    .ok_or_else(|| CliError::usage(cmd, nb, "missing --to <new_path>"))?;
                let new_content = read_stdin_string(cmd, nb)?;
                SupersedeRequest {
                    old_target: old_target.clone(),
                    expect_rev,
                    new_path,
                    new_content,
                    update_old: !opts.no_update_old,
                    op_id: opts.op_id.clone(),
                    actor: opts.actor.clone(),
                    reason: opts.reason.clone(),
                }
            };

            let receipt = engine
                .supersede_doc(req)
                .map_err(|e| CliError::from_core(cmd, nb, &e))?;
            let data =
                serde_json::to_value(&receipt).map_err(|e| CliError::io(cmd, nb, e.to_string()))?;
            if opts.json {
                emit_json_ok(cmd, nb, None, data);
            } else if !opts.quiet {
                println!(
                    "✓ superseded {} → {} ({})",
                    receipt.old_rel_path, receipt.new_rel_path, receipt.new_rev
                );
            }
            Ok(())
        }
        "retire" => {
            let cmd = "doc.retire";
            if rest.len() > 1 {
                return Err(CliError::usage(
                    cmd,
                    nb,
                    "unexpected extra arguments: usage: blink doc retire <target> --expect-rev <rev>",
                ));
            }
            let target = rest.first().ok_or_else(|| {
                CliError::usage(
                    cmd,
                    nb,
                    "usage: blink doc retire <target> --expect-rev <rev>",
                )
            })?;
            let expect_rev = merge_required_rev(cmd, nb, opts.expect_rev.as_deref(), None)?;
            let receipt = engine
                .retire_doc(
                    target,
                    &expect_rev,
                    opts.reason.as_deref(),
                    opts.actor.as_deref(),
                )
                .map_err(|e| CliError::from_core(cmd, nb, &e))?;
            let data =
                serde_json::to_value(&receipt).map_err(|e| CliError::io(cmd, nb, e.to_string()))?;
            if opts.json {
                emit_json_ok(cmd, nb, None, data);
            } else if !opts.quiet {
                println!("✓ retired {} ({})", receipt.rel_path, receipt.new_rev);
            }
            Ok(())
        }
        "list" => {
            let cmd = "doc.list";
            if !rest.is_empty() {
                return Err(CliError::usage(
                    cmd,
                    nb,
                    "unexpected extra arguments: usage: blink doc list [--where k=v] [--prefix p] [--limit n]",
                ));
            }
            let docs = engine
                .query_docs(
                    None,
                    &opts.where_filters,
                    opts.prefix.as_deref(),
                    opts.limit.unwrap_or(50),
                )
                .map_err(|e| CliError::from_boxed(cmd, nb, e))?;
            let data = json!({ "results": docs });
            if opts.json {
                emit_json_ok(cmd, nb, None, data);
            } else if docs.is_empty() {
                println!("no documents");
            } else {
                for d in docs {
                    println!("{}  {}", d.rel_path, d.title);
                }
            }
            Ok(())
        }
        "search" => {
            let cmd = "doc.search";
            let (query_opt, filters) = split_query_and_kv_filters(rest, &opts.where_filters);
            if query_opt.is_none() && filters.is_empty() && opts.prefix.is_none() {
                return Err(CliError::usage(
                    cmd,
                    nb,
                    "usage: blink doc search <query> [--where k=v] [--prefix p]",
                ));
            }
            let docs = engine
                .query_docs(
                    query_opt.as_deref(),
                    &filters,
                    opts.prefix.as_deref(),
                    opts.limit.unwrap_or(20),
                )
                .map_err(|e| CliError::from_boxed(cmd, nb, e))?;
            let data = json!({ "results": docs });
            if opts.json {
                emit_json_ok(cmd, nb, None, data);
            } else if docs.is_empty() {
                println!("no matches");
            } else {
                for d in docs {
                    println!("{}  {}", d.rel_path, d.title);
                }
            }
            Ok(())
        }
        "links" => {
            let cmd = "doc.links";
            if rest.len() > 1 {
                return Err(CliError::usage(
                    cmd,
                    nb,
                    "unexpected extra arguments: usage: blink doc links <target> [--depth <n>] [--direction in|out|both] [--kind <edge_kind>]",
                ));
            }
            let target = rest.first().ok_or_else(|| {
                CliError::usage(
                    cmd,
                    nb,
                    "usage: blink doc links <target> [--depth <n>] [--direction in|out|both] [--kind <edge_kind>]",
                )
            })?;
            let edges = engine
                .doc_links_filtered(
                    target,
                    opts.depth.unwrap_or(1),
                    opts.direction.unwrap_or(GraphDirection::Both),
                    &opts.kinds,
                )
                .map_err(|e| CliError::from_boxed(cmd, nb, e))?;
            let data = json!({ "edges": edges });
            if opts.json {
                emit_json_ok(cmd, nb, None, data);
            } else if edges.is_empty() {
                println!("no links");
            } else {
                for e in edges {
                    println!(
                        "{}:{} -[{}]-> {}",
                        e.src_path,
                        e.src_line,
                        e.kind,
                        e.dst_path.as_deref().unwrap_or(&e.dst)
                    );
                }
            }
            Ok(())
        }
        "graph" => {
            let cmd = "doc.graph";
            if rest.len() > 1 {
                return Err(CliError::usage(
                    cmd,
                    nb,
                    "unexpected extra arguments: usage: blink doc graph [target] [--depth <n>] [--direction in|out|both] [--kind <k>] [--format text|json|mermaid|dot] [--orphans] [--dangling] [--cycles] [--limit <n>]",
                ));
            }
            let target = rest.first().cloned();
            let result = engine
                .doc_graph(&GraphQueryOptions {
                    target,
                    depth: opts.depth.unwrap_or(1),
                    direction: opts.direction.unwrap_or(GraphDirection::Both),
                    kinds: opts.kinds.clone(),
                    prefix: opts.prefix.clone(),
                    where_filters: opts.where_filters.clone(),
                    orphans: opts.orphans,
                    dangling: opts.dangling,
                    cycles: opts.cycles,
                    limit: opts.limit.unwrap_or(200),
                })
                .map_err(|e| CliError::from_boxed(cmd, nb, e))?;
            let fmt = opts.format.unwrap_or(if opts.json {
                GraphFormat::Json
            } else {
                GraphFormat::Text
            });
            match fmt {
                GraphFormat::Mermaid => {
                    let rendered = render_mermaid(&result);
                    if opts.json {
                        let mut data = serde_json::to_value(&result)
                            .map_err(|e| CliError::io(cmd, nb, e.to_string()))?;
                        if let Some(obj) = data.as_object_mut() {
                            obj.insert("format".into(), Value::String("mermaid".into()));
                            obj.insert("rendered".into(), Value::String(rendered));
                        }
                        emit_json_ok(cmd, nb, None, data);
                    } else {
                        print!("{rendered}");
                    }
                }
                GraphFormat::Dot => {
                    let rendered = render_dot(&result);
                    if opts.json {
                        let mut data = serde_json::to_value(&result)
                            .map_err(|e| CliError::io(cmd, nb, e.to_string()))?;
                        if let Some(obj) = data.as_object_mut() {
                            obj.insert("format".into(), Value::String("dot".into()));
                            obj.insert("rendered".into(), Value::String(rendered));
                        }
                        emit_json_ok(cmd, nb, None, data);
                    } else {
                        print!("{rendered}");
                    }
                }
                GraphFormat::Json => {
                    let data = serde_json::to_value(&result)
                        .map_err(|e| CliError::io(cmd, nb, e.to_string()))?;
                    emit_json_ok(cmd, nb, None, data);
                }
                GraphFormat::Text => {
                    if result.nodes.is_empty() && result.edges.is_empty() {
                        println!("empty graph");
                    } else {
                        println!("nodes ({}):", result.nodes.len());
                        for n in &result.nodes {
                            let tag = if n.resolved { "" } else { " [unresolved]" };
                            println!(
                                "  {}  \"{}\" (in={}, out={}){tag}",
                                n.id, n.title, n.in_degree, n.out_degree
                            );
                        }
                        println!("edges ({}):", result.edges.len());
                        for e in &result.edges {
                            println!(
                                "  {}:{} -[{}]-> {}",
                                e.src_path,
                                e.src_line,
                                e.kind,
                                e.dst_path.as_deref().unwrap_or(&e.dst)
                            );
                        }
                    }
                    if let Some(ref orphans) = result.orphans {
                        println!("orphans ({}):", orphans.len());
                        for o in orphans {
                            println!("  {}  \"{}\"", o.id, o.title);
                        }
                    }
                    if let Some(ref dangling) = result.dangling {
                        println!("dangling ({}):", dangling.len());
                        for d in dangling {
                            println!("  {}:{} -[{}]-> {}", d.src_path, d.src_line, d.kind, d.dst);
                        }
                    }
                    if let Some(ref cycles) = result.cycles {
                        println!("cycles ({}):", cycles.len());
                        for c in cycles {
                            println!("  {}", c.join(" -> "));
                        }
                    }
                }
            }
            Ok(())
        }
        "path" => {
            let cmd = "doc.path";
            if rest.len() != 2 {
                return Err(CliError::usage(
                    cmd,
                    nb,
                    "usage: blink doc path <from> <to> [--depth <n>] [--direction in|out|both] [--kind <k>]",
                ));
            }
            let res = engine
                .doc_path(
                    &rest[0],
                    &rest[1],
                    opts.direction.unwrap_or(GraphDirection::Both),
                    &opts.kinds,
                    opts.depth.unwrap_or(6),
                )
                .map_err(|e| CliError::from_boxed(cmd, nb, e))?;
            if opts.json || opts.format == Some(GraphFormat::Json) {
                let data =
                    serde_json::to_value(&res).map_err(|e| CliError::io(cmd, nb, e.to_string()))?;
                emit_json_ok(cmd, nb, None, data);
            } else if !res.found {
                println!("no path found from `{}` to `{}`", res.from, res.to);
            } else if res.hops == 0 {
                println!("{} (0 hops)", res.from);
            } else {
                println!("{} ({} hops):", res.from, res.hops);
                for e in &res.edges {
                    println!(
                        "  {} -[{}]-> {}",
                        e.src_path,
                        e.kind,
                        e.dst_path.as_deref().unwrap_or(&e.dst)
                    );
                }
            }
            Ok(())
        }
        "trail" => {
            let Some(trail_op) = rest.first().map(String::as_str) else {
                return Err(CliError::usage(
                    "doc.trail",
                    nb,
                    "usage: blink doc trail <append|show> [target]",
                ));
            };
            match trail_op {
                "append" => {
                    let cmd = "doc.trail.append";
                    if rest.len() > 2 {
                        return Err(CliError::usage(
                            cmd,
                            nb,
                            "unexpected extra arguments: usage: blink doc trail append <target>",
                        ));
                    }
                    let target = rest.get(1).ok_or_else(|| {
                        CliError::usage(cmd, nb, "usage: blink doc trail append <target>")
                    })?;
                    let input = if opts.stdin_json {
                        let raw = read_stdin_string(cmd, nb)?;
                        let v: Value = serde_json::from_str(&raw).map_err(|e| {
                            CliError::invalid_input(cmd, nb, format!("invalid stdin JSON: {e}"))
                        })?;
                        TrailEventInput {
                            target: target.clone(),
                            op: opts
                                .op
                                .clone()
                                .or_else(|| v.get("op").and_then(Value::as_str).map(str::to_string))
                                .unwrap_or_else(|| "note".to_string()),
                            actor: opts.actor.clone().or_else(|| {
                                v.get("actor").and_then(Value::as_str).map(str::to_string)
                            }),
                            prev_rev: v
                                .get("prev_rev")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                            new_rev: v.get("new_rev").and_then(Value::as_str).map(str::to_string),
                            op_id: opts.op_id.clone().or_else(|| {
                                v.get("op_id").and_then(Value::as_str).map(str::to_string)
                            }),
                            note: opts.reason.clone().or_else(|| {
                                v.get("note").and_then(Value::as_str).map(str::to_string)
                            }),
                        }
                    } else {
                        let note = if is_stdin_tty() {
                            opts.reason.clone()
                        } else {
                            let s = read_stdin_string(cmd, nb)?;
                            if s.trim().is_empty() {
                                opts.reason.clone()
                            } else {
                                Some(s)
                            }
                        };
                        TrailEventInput {
                            target: target.clone(),
                            op: opts.op.clone().unwrap_or_else(|| "note".to_string()),
                            actor: opts.actor.clone(),
                            prev_rev: None,
                            new_rev: None,
                            op_id: opts.op_id.clone(),
                            note,
                        }
                    };
                    let ev = engine
                        .append_trail(input)
                        .map_err(|e| CliError::from_core(cmd, nb, &e))?;
                    let data = serde_json::to_value(&ev)
                        .map_err(|e| CliError::io(cmd, nb, e.to_string()))?;
                    if opts.json {
                        emit_json_ok(cmd, nb, None, data);
                    } else if !opts.quiet {
                        println!("✓ {} ({})", ev.rel_path, ev.op);
                    }
                    Ok(())
                }
                "show" => {
                    let cmd = "doc.trail.show";
                    if rest.len() > 2 {
                        return Err(CliError::usage(
                            cmd,
                            nb,
                            "unexpected extra arguments: usage: blink doc trail show [target]",
                        ));
                    }
                    let target = rest.get(1).map(String::as_str);
                    let events = engine
                        .show_trail(target)
                        .map_err(|e| CliError::from_core(cmd, nb, &e))?;
                    let data = json!({ "events": events });
                    if opts.json {
                        emit_json_ok(cmd, nb, None, data);
                    } else if events.is_empty() {
                        println!("no trail events");
                    } else {
                        for ev in events {
                            let actor = ev.actor.as_deref().unwrap_or("-");
                            let note = ev.note.as_deref().unwrap_or("");
                            println!("{} [{}] {} ({}) {}", ev.at, ev.op, ev.target, actor, note);
                        }
                    }
                    Ok(())
                }
                other => Err(CliError::usage(
                    "doc.trail",
                    nb,
                    format!("unknown trail subcommand `{other}`"),
                )),
            }
        }
        "notebooks" => {
            let cmd = "doc.notebooks";
            if !rest.is_empty() {
                return Err(CliError::usage(
                    cmd,
                    nb,
                    "unexpected extra arguments: usage: blink doc notebooks",
                ));
            }
            let list = engine
                .list_notebooks()
                .map_err(|e| CliError::io(cmd, nb, e.to_string()))?;
            let data = json!({ "notebooks": list });
            if opts.json {
                emit_json_ok(cmd, nb, None, data);
            } else {
                for n in list {
                    let mark = if n.active { "*" } else { " " };
                    println!("{mark} {}  {}", n.name, n.path.display());
                }
            }
            Ok(())
        }
        other => Err(CliError::usage(
            "doc",
            nb,
            format!("unknown doc subcommand `{other}`"),
        )),
    }
}

#[derive(Deserialize)]
struct BatchLine {
    #[serde(default)]
    id: Option<Value>,
    op: String,
    #[serde(default)]
    notebook: Option<String>,
    #[serde(default)]
    args: Value,
}

pub fn run_batch(home: PathBuf, default_notebook: Option<&str>) -> Result<i32, CliError> {
    if is_stdin_tty() {
        return Err(CliError::invalid_input(
            "batch",
            default_notebook.unwrap_or("active"),
            "batch mode requires NDJSON input on stdin (not a TTY)",
        ));
    }

    let mut engines: HashMap<String, Blink> = HashMap::new();
    let mut worst_exit = 0i32;

    let stdin = io::stdin();
    let mut reader = io::BufReader::new(stdin.lock());
    let mut raw_buf: Vec<u8> = Vec::new();
    let mut line_no = 0usize;
    loop {
        raw_buf.clear();
        let n = match read_line_capped(&mut reader, &mut raw_buf, MAX_NOTE_BYTES as usize) {
            Ok(Some(n)) => n,
            Ok(None) => {
                line_no += 1;
                let err = CliError::invalid_input(
                    "batch",
                    default_notebook.unwrap_or("active"),
                    format!("NDJSON line {line_no} exceeds maximum size ({MAX_NOTE_BYTES} bytes)"),
                );
                println!("{}", format_json_err(&err, None));
                worst_exit = pick_worse_exit(worst_exit, err.exit_code());
                continue;
            }
            Err(e) => {
                let err =
                    CliError::io("batch", default_notebook.unwrap_or("active"), e.to_string());
                println!("{}", format_json_err(&err, None));
                worst_exit = pick_worse_exit(worst_exit, err.exit_code());
                break;
            }
        };
        if n == 0 {
            break;
        }
        line_no += 1;
        let line = match String::from_utf8(std::mem::take(&mut raw_buf)) {
            Ok(s) => s,
            Err(e) => {
                raw_buf = e.into_bytes();
                let err = CliError::invalid_input(
                    "batch",
                    default_notebook.unwrap_or("active"),
                    format!("invalid UTF-8 on NDJSON line {line_no}"),
                );
                println!("{}", format_json_err(&err, None));
                worst_exit = pick_worse_exit(worst_exit, err.exit_code());
                continue;
            }
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: BatchLine = match serde_json::from_str(trimmed) {
            Ok(r) => r,
            Err(e) => {
                let err = CliError::invalid_input(
                    "batch",
                    default_notebook.unwrap_or("active"),
                    format!("invalid NDJSON request on line {line_no}: {e}"),
                );
                println!("{}", format_json_err(&err, None));
                worst_exit = pick_worse_exit(worst_exit, err.exit_code());
                continue;
            }
        };

        if req.notebook.as_deref().is_some_and(|n| n.trim().is_empty()) {
            let err = CliError::invalid_input(
                &req.op,
                default_notebook.unwrap_or("active"),
                "`notebook` cannot be empty",
            );
            println!("{}", format_json_err(&err, req.id.as_ref()));
            worst_exit = pick_worse_exit(worst_exit, err.exit_code());
            continue;
        }
        let nb_key = req
            .notebook
            .as_deref()
            .or(default_notebook)
            .unwrap_or("")
            .to_string();
        if !engines.contains_key(&nb_key) {
            if engines.len() >= 64 {
                engines.clear();
            }
            let nb_opt = if nb_key.is_empty() {
                None
            } else {
                Some(nb_key.as_str())
            };
            match Blink::with_home_and_notebook(home.clone(), nb_opt) {
                Ok(eng) => {
                    engines.insert(nb_key.clone(), eng);
                }
                Err(e) => {
                    let err = CliError::invalid_input(
                        &req.op,
                        if nb_key.is_empty() { "active" } else { &nb_key },
                        e.to_string(),
                    );
                    println!("{}", format_json_err(&err, req.id.as_ref()));
                    worst_exit = pick_worse_exit(worst_exit, err.exit_code());
                    continue;
                }
            }
        }
        let Some(engine) = engines.get(&nb_key) else {
            continue;
        };
        match exec_batch_op(engine, &req.op, &req.args) {
            Ok((cmd, data)) => {
                println!(
                    "{}",
                    format_json_ok(&cmd, &engine.paths().notebook_name, req.id.as_ref(), data)
                );
            }
            Err(err) => {
                println!("{}", format_json_err(&err, req.id.as_ref()));
                worst_exit = pick_worse_exit(worst_exit, err.exit_code());
            }
        }
    }

    Ok(worst_exit)
}

fn exec_batch_op(engine: &Blink, op: &str, args: &Value) -> Result<(String, Value), CliError> {
    let nb = engine.paths().notebook_name.as_str();
    match op {
        "put" => {
            let cmd = "doc.put";
            let path = args
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| CliError::invalid_input(cmd, nb, "put requires `args.path`"))?;
            let content = args
                .get("content")
                .and_then(Value::as_str)
                .ok_or_else(|| CliError::invalid_input(cmd, nb, "put requires `args.content`"))?;
            let raw_rev = parse_optional_json_str(args, "expect_rev", cmd, nb)?;
            let create_only = args
                .get("create_only")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let (exp, create) = resolve_put_rev(cmd, nb, raw_rev.as_deref(), None, create_only)?;
            let receipt = engine
                .put_file(Path::new(path), content, exp.as_deref(), create)
                .map_err(|e| CliError::from_core(cmd, nb, &e))?;
            let rel_path = engine
                .substrate()
                .paths()
                .rel_path(&receipt.path)
                .unwrap_or_else(|_| path.to_string());
            Ok((
                cmd.into(),
                json!({
                    "path": receipt.path,
                    "rel_path": rel_path,
                    "stable_id": receipt.stable_id,
                    "docid": receipt.new_docid,
                    "prev_rev": receipt.prev_rev,
                    "rev": receipt.new_rev,
                }),
            ))
        }
        "get" => {
            let cmd = "doc.get";
            let target = args
                .get("target")
                .and_then(Value::as_str)
                .ok_or_else(|| CliError::invalid_input(cmd, nb, "get requires `args.target`"))?;
            let backlinks = args
                .get("backlinks")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let view = engine
                .get_doc(target, backlinks)
                .map_err(|e| CliError::from_boxed(cmd, nb, e))?;
            Ok((
                cmd.into(),
                serde_json::to_value(&view).map_err(|e| CliError::io(cmd, nb, e.to_string()))?,
            ))
        }
        "amend" => {
            let cmd = "doc.amend";
            let target = args
                .get("target")
                .and_then(Value::as_str)
                .ok_or_else(|| CliError::invalid_input(cmd, nb, "amend requires `args.target`"))?;
            let expect_rev = parse_required_json_str(args, "expect_rev", cmd, nb)?;
            let prop_ops = if let Some(ops_val) = args.get("prop_ops") {
                parse_json_prop_ops(cmd, nb, ops_val)?
            } else {
                Vec::new()
            };
            let replace_body = args
                .get("replace_body")
                .and_then(Value::as_str)
                .map(str::to_string);
            if prop_ops.is_empty() && replace_body.is_none() {
                return Err(CliError::invalid_input(
                    cmd,
                    nb,
                    "amend requires `prop_ops` or `replace_body`",
                ));
            }
            let receipt = engine
                .amend_file(target, expect_rev, prop_ops, replace_body)
                .map_err(|e| CliError::from_core(cmd, nb, &e))?;
            let rel_path = engine
                .substrate()
                .paths()
                .rel_path(&receipt.path)
                .unwrap_or_else(|_| receipt.path.to_string_lossy().into_owned());
            Ok((
                cmd.into(),
                json!({
                    "path": receipt.path,
                    "rel_path": rel_path,
                    "stable_id": receipt.stable_id,
                    "prev_rev": receipt.prev_rev,
                    "rev": receipt.new_rev,
                }),
            ))
        }
        "supersede" => {
            let cmd = "doc.supersede";
            let old_target = args
                .get("old_target")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    CliError::invalid_input(cmd, nb, "supersede requires `args.old_target`")
                })?
                .to_string();
            let expect_rev = parse_required_json_str(args, "expect_rev", cmd, nb)?.to_string();
            let new_path = args
                .get("new_path")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    CliError::invalid_input(cmd, nb, "supersede requires `args.new_path`")
                })?;
            let new_content = args
                .get("new_content")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    CliError::invalid_input(cmd, nb, "supersede requires `args.new_content`")
                })?
                .to_string();
            let update_old = args
                .get("update_old")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let receipt = engine
                .supersede_doc(SupersedeRequest {
                    old_target,
                    expect_rev,
                    new_path: PathBuf::from(new_path),
                    new_content,
                    update_old,
                    op_id: args
                        .get("op_id")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    actor: args
                        .get("actor")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    reason: args
                        .get("reason")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                })
                .map_err(|e| CliError::from_core(cmd, nb, &e))?;
            Ok((
                cmd.into(),
                serde_json::to_value(&receipt).map_err(|e| CliError::io(cmd, nb, e.to_string()))?,
            ))
        }
        "retire" => {
            let cmd = "doc.retire";
            let target = args
                .get("target")
                .and_then(Value::as_str)
                .ok_or_else(|| CliError::invalid_input(cmd, nb, "retire requires `args.target`"))?;
            let expect_rev = parse_required_json_str(args, "expect_rev", cmd, nb)?;
            let receipt = engine
                .retire_doc(
                    target,
                    expect_rev,
                    args.get("reason").and_then(Value::as_str),
                    args.get("actor").and_then(Value::as_str),
                )
                .map_err(|e| CliError::from_core(cmd, nb, &e))?;
            Ok((
                cmd.into(),
                serde_json::to_value(&receipt).map_err(|e| CliError::io(cmd, nb, e.to_string()))?,
            ))
        }
        "list" | "search" => {
            let cmd = if op == "list" {
                "doc.list"
            } else {
                "doc.search"
            };
            let query = args.get("query").and_then(Value::as_str);
            let prefix = args.get("prefix").and_then(Value::as_str);
            let limit = match args.get("limit") {
                None => {
                    if op == "list" {
                        50
                    } else {
                        20
                    }
                }
                Some(v) => {
                    let Some(n) = v.as_u64() else {
                        return Err(CliError::invalid_input(
                            cmd,
                            nb,
                            "`args.limit` must be a positive integer",
                        ));
                    };
                    if n == 0 {
                        return Err(CliError::invalid_input(
                            cmd,
                            nb,
                            "`args.limit` must be >= 1",
                        ));
                    }
                    u32::try_from(n).unwrap_or(u32::MAX)
                }
            };
            let filters = parse_batch_filters(args.get("where"), cmd, nb)?;
            let docs = engine
                .query_docs(query, &filters, prefix, limit)
                .map_err(|e| CliError::from_boxed(cmd, nb, e))?;
            Ok((cmd.into(), json!({ "results": docs })))
        }
        "links" => {
            let cmd = "doc.links";
            let target = args
                .get("target")
                .and_then(Value::as_str)
                .ok_or_else(|| CliError::invalid_input(cmd, nb, "links requires `args.target`"))?;
            let depth = parse_pos_u32_opt(args.get("depth"), "depth", cmd, nb, 1)?;
            let direction = parse_direction_arg(args, cmd, nb)?;
            let kinds = parse_kinds_arg(args);
            let edges = engine
                .doc_links_filtered(target, depth, direction, &kinds)
                .map_err(|e| CliError::from_boxed(cmd, nb, e))?;
            Ok((cmd.into(), json!({ "edges": edges })))
        }
        "graph" => {
            let cmd = "doc.graph";
            let target = args
                .get("target")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let depth = parse_pos_u32_opt(args.get("depth"), "depth", cmd, nb, 1)?;
            let limit = parse_pos_u32_opt(args.get("limit"), "limit", cmd, nb, 200)?;
            let direction = parse_direction_arg(args, cmd, nb)?;
            let format = parse_format_arg(args, cmd, nb)?;
            let kinds = parse_kinds_arg(args);
            let prefix = args
                .get("prefix")
                .and_then(Value::as_str)
                .map(str::to_string);
            let where_filters = parse_batch_filters(args.get("where"), cmd, nb)?;
            let orphans = args
                .get("orphans")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let dangling = args
                .get("dangling")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let cycles = args.get("cycles").and_then(Value::as_bool).unwrap_or(false);
            let result = engine
                .doc_graph(&GraphQueryOptions {
                    target,
                    depth,
                    direction,
                    kinds,
                    prefix,
                    where_filters,
                    orphans,
                    dangling,
                    cycles,
                    limit,
                })
                .map_err(|e| CliError::from_boxed(cmd, nb, e))?;
            let mut data =
                serde_json::to_value(&result).map_err(|e| CliError::io(cmd, nb, e.to_string()))?;
            if let Some(obj) = data.as_object_mut() {
                match format {
                    GraphFormat::Mermaid => {
                        obj.insert("format".into(), Value::String("mermaid".into()));
                        obj.insert("rendered".into(), Value::String(render_mermaid(&result)));
                    }
                    GraphFormat::Dot => {
                        obj.insert("format".into(), Value::String("dot".into()));
                        obj.insert("rendered".into(), Value::String(render_dot(&result)));
                    }
                    GraphFormat::Json | GraphFormat::Text => {}
                }
            }
            Ok((cmd.into(), data))
        }
        "path" => {
            let cmd = "doc.path";
            let from = args
                .get("from")
                .and_then(Value::as_str)
                .ok_or_else(|| CliError::invalid_input(cmd, nb, "path requires `args.from`"))?;
            let to = args
                .get("to")
                .and_then(Value::as_str)
                .ok_or_else(|| CliError::invalid_input(cmd, nb, "path requires `args.to`"))?;
            let depth_val = args.get("max_depth").or_else(|| args.get("depth"));
            let max_depth = parse_pos_u32_opt(depth_val, "max_depth", cmd, nb, 6)?;
            let direction = parse_direction_arg(args, cmd, nb)?;
            let kinds = parse_kinds_arg(args);
            let res = engine
                .doc_path(from, to, direction, &kinds, max_depth)
                .map_err(|e| CliError::from_boxed(cmd, nb, e))?;
            Ok((
                cmd.into(),
                serde_json::to_value(&res).map_err(|e| CliError::io(cmd, nb, e.to_string()))?,
            ))
        }
        "trail_append" => {
            let cmd = "doc.trail.append";
            let target = args
                .get("target")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    CliError::invalid_input(cmd, nb, "trail_append requires `args.target`")
                })?
                .to_string();
            let ev = engine
                .append_trail(TrailEventInput {
                    target,
                    op: args
                        .get("op")
                        .and_then(Value::as_str)
                        .unwrap_or("note")
                        .to_string(),
                    actor: args
                        .get("actor")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    prev_rev: args
                        .get("prev_rev")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    new_rev: args
                        .get("new_rev")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    op_id: args
                        .get("op_id")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    note: args.get("note").and_then(Value::as_str).map(str::to_string),
                })
                .map_err(|e| CliError::from_core(cmd, nb, &e))?;
            Ok((
                cmd.into(),
                serde_json::to_value(&ev).map_err(|e| CliError::io(cmd, nb, e.to_string()))?,
            ))
        }
        "trail_show" => {
            let cmd = "doc.trail.show";
            let target = args.get("target").and_then(Value::as_str);
            let events = engine
                .show_trail(target)
                .map_err(|e| CliError::from_core(cmd, nb, &e))?;
            Ok((cmd.into(), json!({ "events": events })))
        }
        "notebooks" => {
            let cmd = "doc.notebooks";
            let list = engine
                .list_notebooks()
                .map_err(|e| CliError::io(cmd, nb, e.to_string()))?;
            Ok((cmd.into(), json!({ "notebooks": list })))
        }
        other => Err(CliError::usage(
            "batch",
            nb,
            format!("unknown batch op `{other}`"),
        )),
    }
}

fn pick_worse_exit(current: i32, candidate: i32) -> i32 {
    if current == 0 {
        return candidate;
    }
    let rank = |code: i32| -> usize {
        match code {
            4 => 6,
            3 => 5,
            6 => 4,
            5 => 3,
            2 => 2,
            1 => 1,
            _ => 0,
        }
    };
    if rank(candidate) > rank(current) {
        candidate
    } else {
        current
    }
}

fn read_line_capped<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) -> io::Result<Option<usize>> {
    loop {
        let avail = reader.fill_buf()?;
        if avail.is_empty() {
            return Ok(Some(buf.len()));
        }
        if let Some(pos) = avail.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if buf.len() + take > max_bytes {
                reader.consume(take);
                return Ok(None);
            }
            buf.extend_from_slice(&avail[..take]);
            reader.consume(take);
            return Ok(Some(buf.len()));
        }
        let len = avail.len();
        if buf.len() + len > max_bytes {
            reader.consume(len);
            loop {
                let rest = reader.fill_buf()?;
                if rest.is_empty() {
                    break;
                }
                if let Some(pos) = rest.iter().position(|&b| b == b'\n') {
                    reader.consume(pos + 1);
                    break;
                }
                let rlen = rest.len();
                reader.consume(rlen);
            }
            return Ok(None);
        }
        buf.extend_from_slice(avail);
        reader.consume(len);
    }
}

fn read_stdin_string(cmd: &str, nb: &str) -> Result<String, CliError> {
    if is_stdin_tty() {
        return Err(CliError::invalid_input(
            cmd,
            nb,
            "expected payload on stdin (not a TTY)",
        ));
    }
    let mut bytes = Vec::new();
    io::stdin()
        .take(MAX_NOTE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| CliError::io(cmd, nb, e.to_string()))?;
    if bytes.len() as u64 > MAX_NOTE_BYTES {
        return Err(CliError::invalid_input(
            cmd,
            nb,
            format!("stdin payload exceeds maximum size ({MAX_NOTE_BYTES} bytes)"),
        ));
    }
    String::from_utf8(bytes)
        .map_err(|e| CliError::invalid_input(cmd, nb, format!("stdin is not valid UTF-8: {e}")))
}

fn resolve_put_rev(
    cmd: &str,
    nb: &str,
    flag_rev: Option<&str>,
    json_rev: Option<&str>,
    json_create: bool,
) -> Result<(Option<String>, bool), CliError> {
    if flag_rev.is_some_and(|s| s.trim().is_empty())
        || json_rev.is_some_and(|s| s.trim().is_empty())
    {
        return Err(CliError::usage(cmd, nb, "expect_rev cannot be empty"));
    }
    let f = flag_rev.map(str::trim);
    let j = json_rev.map(str::trim);
    if let (Some(fv), Some(jv)) = (f, j) {
        if fv != jv {
            return Err(CliError::invalid_input(
                cmd,
                nb,
                "--expect-rev flag disagrees with stdin JSON expect_rev",
            ));
        }
    }
    let chosen = f.or(j);
    if chosen == Some("none") {
        return Ok((None, true));
    }
    if json_create && chosen.is_some() {
        return Err(CliError::invalid_input(
            cmd,
            nb,
            "cannot combine create_only=true with a non-none expect_rev",
        ));
    }
    Ok((chosen.map(str::to_string), json_create))
}

fn merge_required_rev(
    cmd: &str,
    nb: &str,
    flag_rev: Option<&str>,
    json_rev: Option<&str>,
) -> Result<String, CliError> {
    if flag_rev.is_some_and(|s| s.trim().is_empty())
        || json_rev.is_some_and(|s| s.trim().is_empty())
    {
        return Err(CliError::usage(cmd, nb, "expect_rev cannot be empty"));
    }
    let f = flag_rev.map(str::trim);
    let j = json_rev.map(str::trim);
    match (f, j) {
        (Some(fv), Some(jv)) if fv != jv => Err(CliError::invalid_input(
            cmd,
            nb,
            "--expect-rev flag disagrees with stdin JSON expect_rev",
        )),
        (Some(fv), _) => Ok(fv.to_string()),
        (None, Some(jv)) => Ok(jv.to_string()),
        (None, None) => Err(CliError::usage(
            cmd,
            nb,
            "missing required --expect-rev <rev>",
        )),
    }
}

fn parse_cli_prop_ops(cmd: &str, nb: &str, opts: &CliOptions) -> Result<Vec<PropOp>, CliError> {
    let mut ops = Vec::new();
    for raw in &opts.prop_set {
        let (k, v) = raw.split_once('=').ok_or_else(|| {
            CliError::invalid_input(cmd, nb, format!("--set expects key=value, got `{raw}`"))
        })?;
        ops.push(PropOp::Set {
            key: k.trim().to_string(),
            value: parse_cli_yaml_scalar(v),
        });
    }
    for raw in &opts.prop_add {
        let (k, v) = raw.split_once('=').ok_or_else(|| {
            CliError::invalid_input(cmd, nb, format!("--add expects key=value, got `{raw}`"))
        })?;
        ops.push(PropOp::AddToList {
            key: k.trim().to_string(),
            values: vec![parse_cli_yaml_scalar(v)],
        });
    }
    for raw in &opts.prop_remove {
        let (k, v) = raw.split_once('=').ok_or_else(|| {
            CliError::invalid_input(cmd, nb, format!("--remove expects key=value, got `{raw}`"))
        })?;
        ops.push(PropOp::RemoveFromList {
            key: k.trim().to_string(),
            values: vec![parse_cli_yaml_scalar(v)],
        });
    }
    for k in &opts.prop_unset {
        ops.push(PropOp::Unset {
            key: k.trim().to_string(),
        });
    }
    Ok(ops)
}

fn parse_cli_yaml_scalar(raw: &str) -> YamlValue {
    let trimmed = raw.trim();
    if trimmed == "true" {
        YamlValue::Bool(true)
    } else if trimmed == "false" {
        YamlValue::Bool(false)
    } else if trimmed == "null" {
        YamlValue::Null
    } else if let Ok(i) = trimmed.parse::<i64>() {
        YamlValue::Int(i)
    } else {
        YamlValue::String(trimmed.to_string())
    }
}

fn parse_json_prop_ops(cmd: &str, nb: &str, val: &Value) -> Result<Vec<PropOp>, CliError> {
    let arr = val
        .as_array()
        .ok_or_else(|| CliError::invalid_input(cmd, nb, "`prop_ops` must be a JSON array"))?;
    let mut ops = Vec::with_capacity(arr.len());
    for item in arr {
        let op_name = item
            .get("op")
            .and_then(Value::as_str)
            .ok_or_else(|| CliError::invalid_input(cmd, nb, "prop_ops item requires `op`"))?;
        let key = item
            .get("key")
            .and_then(Value::as_str)
            .ok_or_else(|| CliError::invalid_input(cmd, nb, "prop_ops item requires `key`"))?
            .to_string();
        match op_name {
            "set" => {
                let v = item.get("value").ok_or_else(|| {
                    CliError::invalid_input(cmd, nb, "prop_ops `set` requires `value`")
                })?;
                ops.push(PropOp::Set {
                    key,
                    value: json_to_yaml_value(v),
                });
            }
            "add" => {
                let values = extract_json_values_list(cmd, nb, item)?;
                ops.push(PropOp::AddToList { key, values });
            }
            "remove" => {
                let values = extract_json_values_list(cmd, nb, item)?;
                ops.push(PropOp::RemoveFromList { key, values });
            }
            "unset" => ops.push(PropOp::Unset { key }),
            other => {
                return Err(CliError::invalid_input(
                    cmd,
                    nb,
                    format!("unknown prop_op `{other}`"),
                ));
            }
        }
    }
    Ok(ops)
}

fn extract_json_values_list(cmd: &str, nb: &str, item: &Value) -> Result<Vec<YamlValue>, CliError> {
    if let Some(arr) = item.get("values").and_then(Value::as_array) {
        return Ok(arr.iter().map(json_to_yaml_value).collect());
    }
    if let Some(v) = item.get("value") {
        return Ok(vec![json_to_yaml_value(v)]);
    }
    Err(CliError::invalid_input(
        cmd,
        nb,
        "prop_ops `add`/`remove` requires `value` or `values`",
    ))
}

fn json_to_yaml_value(v: &Value) -> YamlValue {
    match v {
        Value::Null => YamlValue::Null,
        Value::Bool(b) => YamlValue::Bool(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                YamlValue::Int(i)
            } else {
                YamlValue::Float(n.to_string())
            }
        }
        Value::String(s) => YamlValue::String(s.clone()),
        Value::Array(arr) => YamlValue::Seq(arr.iter().map(json_to_yaml_value).collect()),
        Value::Object(map) => YamlValue::Map(
            map.iter()
                .map(|(k, val)| (k.clone(), json_to_yaml_value(val)))
                .collect(),
        ),
    }
}

fn parse_optional_json_str(
    val: &Value,
    field: &str,
    cmd: &str,
    nb: &str,
) -> Result<Option<String>, CliError> {
    match val.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(CliError::invalid_input(
            cmd,
            nb,
            format!("`{field}` must be a string"),
        )),
    }
}

fn parse_required_json_str<'a>(
    args: &'a Value,
    field: &str,
    cmd: &str,
    nb: &str,
) -> Result<&'a str, CliError> {
    match args.get(field) {
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(s.as_str()),
        Some(Value::String(_)) | None | Some(Value::Null) => Err(CliError::usage(
            cmd,
            nb,
            format!("{cmd} requires `args.{field}`"),
        )),
        Some(_) => Err(CliError::invalid_input(
            cmd,
            nb,
            format!("`args.{field}` must be a string"),
        )),
    }
}

fn parse_batch_filters(
    val: Option<&Value>,
    cmd: &str,
    nb: &str,
) -> Result<Vec<(String, String)>, CliError> {
    let Some(v) = val else {
        return Ok(Vec::new());
    };
    if v.is_null() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    if let Some(obj) = v.as_object() {
        for (k, val) in obj {
            if k.trim().is_empty() {
                return Err(CliError::invalid_input(
                    cmd,
                    nb,
                    "`args.where` keys cannot be empty",
                ));
            }
            let s = match val {
                Value::String(s) => s.clone(),
                Value::Bool(b) => b.to_string(),
                Value::Number(n) => n.to_string(),
                _ => {
                    return Err(CliError::invalid_input(
                        cmd,
                        nb,
                        format!("`args.where.{k}` must be a string, number, or boolean"),
                    ));
                }
            };
            out.push((k.clone(), s));
        }
    } else if let Some(arr) = v.as_array() {
        for item in arr {
            let Some(raw) = item.as_str() else {
                return Err(CliError::invalid_input(
                    cmd,
                    nb,
                    "`args.where` array entries must be `key=value` strings",
                ));
            };
            let Some((k, val)) = raw.split_once('=') else {
                return Err(CliError::invalid_input(
                    cmd,
                    nb,
                    format!("`args.where` entry `{raw}` must be `key=value`"),
                ));
            };
            if k.trim().is_empty() {
                return Err(CliError::invalid_input(
                    cmd,
                    nb,
                    "`args.where` keys cannot be empty",
                ));
            }
            out.push((k.trim().to_string(), val.trim().to_string()));
        }
    } else {
        return Err(CliError::invalid_input(
            cmd,
            nb,
            "`args.where` must be an object or array of `key=value` strings",
        ));
    }
    Ok(out)
}

pub fn split_query_and_kv_filters(
    tokens: &[String],
    existing_filters: &[(String, String)],
) -> (Option<String>, Vec<(String, String)>) {
    let mut filters = existing_filters.to_vec();
    let mut query_terms = Vec::new();
    for tok in tokens {
        if let Some((k, v)) = parse_kv_filter_token(tok) {
            filters.push((k, v));
        } else {
            query_terms.push(tok.as_str());
        }
    }
    let query = query_terms.join(" ");
    let trimmed = query.trim();
    let query_opt = if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    };
    (query_opt, filters)
}

pub fn parse_kv_filter_token(tok: &str) -> Option<(String, String)> {
    let (k, v) = tok.split_once('=')?;
    if k.is_empty() || v.is_empty() {
        return None;
    }
    let mut chars = k.chars();
    let first = chars.next()?;
    if !(first.is_ascii_alphabetic() || first == '_') {
        return None;
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    Some((k.to_string(), v.to_string()))
}

fn parse_pos_u32_opt(
    val: Option<&Value>,
    field: &str,
    cmd: &str,
    nb: &str,
    default: u32,
) -> Result<u32, CliError> {
    let Some(v) = val else {
        return Ok(default);
    };
    let Some(n) = v.as_u64() else {
        return Err(CliError::invalid_input(
            cmd,
            nb,
            format!("`args.{field}` must be a positive integer"),
        ));
    };
    if n == 0 {
        return Err(CliError::invalid_input(
            cmd,
            nb,
            format!("`args.{field}` must be >= 1"),
        ));
    }
    Ok(u32::try_from(n).unwrap_or(u32::MAX))
}

fn parse_kinds_arg(args: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(arr) = args.get("kinds").and_then(Value::as_array) {
        for item in arr {
            if let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                out.push(s.to_string());
            }
        }
    }
    if let Some(single) = args
        .get("kind")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        out.push(single.to_string());
    }
    out
}

fn parse_direction_arg(args: &Value, cmd: &str, nb: &str) -> Result<GraphDirection, CliError> {
    match args.get("direction") {
        None | Some(Value::Null) => Ok(GraphDirection::Both),
        Some(Value::String(raw)) => GraphDirection::parse(raw).ok_or_else(|| {
            CliError::invalid_input(
                cmd,
                nb,
                format!("invalid `direction` `{raw}` (expected in|out|both)"),
            )
        }),
        Some(_) => Err(CliError::invalid_input(
            cmd,
            nb,
            "`args.direction` must be a string (in|out|both)",
        )),
    }
}

fn parse_format_arg(args: &Value, cmd: &str, nb: &str) -> Result<GraphFormat, CliError> {
    match args.get("format") {
        None | Some(Value::Null) => Ok(GraphFormat::Json),
        Some(Value::String(raw)) => GraphFormat::parse(raw).ok_or_else(|| {
            CliError::invalid_input(
                cmd,
                nb,
                format!("invalid `format` `{raw}` (expected json|mermaid|dot|text)"),
            )
        }),
        Some(_) => Err(CliError::invalid_input(
            cmd,
            nb,
            "`args.format` must be a string (json|mermaid|dot|text)",
        )),
    }
}
