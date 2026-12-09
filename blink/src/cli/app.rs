use std::env;
use std::io;
use std::path::{Path, PathBuf};

use blink_core::paths::{
    clear_configured_home, expand_tilde, read_configured_home, resolve_blink_home_info,
    write_configured_home, HomeSource,
};

use crate::adapters::checkbox::{create_checkbox_ref, normalize_checkbox_capture};
#[cfg(feature = "bench")]
use crate::bench;
use crate::engine::{Blink, CaptureOutcome, RecallOptions};

use super::block::{capture_from_editor, capture_from_stdin};
use super::ext::run_external;
use super::io::is_stdin_tty;
use super::open::open_top_result;
use super::output::{
    print_advanced_help, print_capture, print_count_action, print_doctor, print_help,
    print_matches, print_version,
};
use super::prompt::run_meet;
use super::repl::run_prompt_lazy_with_home;
use super::route::{resolve_route, HomeAction, RouteAction, TodoAction};
use super::todo::{run_done, run_list};

pub struct CliOptions {
    pub open: bool,
    pub explain: bool,
    pub json: bool,
    pub verbose: bool,
    pub no_index: bool,
    pub quiet: bool,
    pub days: Option<u32>,
    pub home: Option<PathBuf>,
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    let (filtered, opts) = parse_args(args);
    let stdin_tty = is_stdin_tty();
    let action = resolve_route(&filtered, stdin_tty);

    match action {
        RouteAction::Help => {
            print_help();
            Ok(())
        }
        RouteAction::AdvancedHelp => {
            print_advanced_help();
            Ok(())
        }
        RouteAction::Version => {
            print_version();
            Ok(())
        }
        RouteAction::Home(home_action) => run_home_command(home_action, &opts),
        RouteAction::Prompt => {
            let home_override = opts.home.clone();
            let resolved_home = resolve_blink_home_info(home_override.as_deref()).0;
            run_prompt_lazy_with_home(home_override, move || Blink::with_home(resolved_home))
        }
        RouteAction::Ext { name, args } => run_external(&name, &args),
        other => {
            let (resolved_home, _) = resolve_blink_home_info(opts.home.as_deref());
            let engine = Blink::with_home(resolved_home);
            dispatch(&engine, other, &opts, stdin_tty)
        }
    }
}

pub(crate) fn format_store_write_error(err: &io::Error, home: &Path) -> String {
    match err.kind() {
        io::ErrorKind::PermissionDenied
        | io::ErrorKind::NotFound
        | io::ErrorKind::ReadOnlyFilesystem => format!(
            "cannot write to blink home ({}): {err}\n\
             hint: set a writable folder with `blink home <writable-path>` or `export BLINK_HOME=\"<writable-path>\"`",
            home.display()
        ),
        _ => format!("{} ({})", err, home.display()),
    }
}

fn run_home_command(
    action: HomeAction,
    opts: &CliOptions,
) -> Result<(), Box<dyn std::error::Error>> {
    match action {
        HomeAction::Show => {
            let (path, source) = resolve_blink_home_info(opts.home.as_deref());
            let configured = read_configured_home();
            if opts.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "home": path,
                        "source": source.as_str(),
                        "configured": configured,
                    }))?
                );
            } else {
                println!("{} ({})", path.display(), source.as_str());
                if source == HomeSource::EnvVar {
                    if let Some(cfg) = configured {
                        println!(
                            "  note: saved config ({}) is currently overridden by BLINK_HOME",
                            cfg.display()
                        );
                    }
                }
            }
            Ok(())
        }
        HomeAction::Set(raw) => {
            let written = write_configured_home(&raw).map_err(|err| {
                io::Error::new(
                    err.kind(),
                    format!(
                        "cannot set blink home to `{}`: {err}",
                        expand_tilde(&raw).display()
                    ),
                )
            })?;
            let (effective, source) = resolve_blink_home_info(opts.home.as_deref());
            if opts.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "home": written,
                        "effective": effective,
                        "source": source.as_str(),
                    }))?
                );
            } else {
                println!("\u{2713} blink home set to {}", written.display());
                if source != HomeSource::SavedConfig {
                    println!(
                        "  note: current effective home is {} (from {})",
                        effective.display(),
                        source.as_str()
                    );
                }
            }
            Ok(())
        }
        HomeAction::Reset => {
            clear_configured_home()?;
            let (path, source) = resolve_blink_home_info(opts.home.as_deref());
            if opts.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "home": path,
                        "source": source.as_str(),
                        "reset": true,
                    }))?
                );
            } else {
                println!(
                    "\u{2713} reset blink home; now using {} ({})",
                    path.display(),
                    source.as_str()
                );
            }
            Ok(())
        }
    }
}

fn parse_args(args: Vec<String>) -> (Vec<String>, CliOptions) {
    let mut opts = CliOptions {
        open: false,
        explain: false,
        json: false,
        verbose: false,
        no_index: false,
        quiet: false,
        days: None,
        home: None,
    };

    let mut filtered = Vec::new();
    let mut iter = args.into_iter().peekable();
    while let Some(a) = iter.next() {
        if let Some(raw_home) = a.strip_prefix("--home=") {
            if !raw_home.trim().is_empty() {
                opts.home = Some(expand_tilde(raw_home));
            }
            continue;
        }
        match a.as_str() {
            "--open" => opts.open = true,
            "--explain" => opts.explain = true,
            "--json" => opts.json = true,
            "--verbose" | "-v" => opts.verbose = true,
            "--no-index" => opts.no_index = true,
            "-q" | "--quiet" => opts.quiet = true,
            "--days" => {
                // Only consume the next token if it is a valid count, otherwise
                // leave it in place so it can still be routed (e.g. a query word).
                if let Some(n) = iter.peek().and_then(|v| v.parse::<u32>().ok()) {
                    opts.days = Some(n);
                    iter.next();
                }
            }
            "--home" => {
                if let Some(next_val) = iter.peek().filter(|v| !v.trim().is_empty()) {
                    opts.home = Some(expand_tilde(next_val));
                    iter.next();
                }
            }
            _ => filtered.push(a),
        }
    }

    (filtered, opts)
}

fn dispatch(
    engine: &Blink,
    action: RouteAction,
    opts: &CliOptions,
    stdin_tty: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    match action {
        RouteAction::Help
        | RouteAction::AdvancedHelp
        | RouteAction::Version
        | RouteAction::Home(_)
        | RouteAction::Prompt
        | RouteAction::Ext { .. } => unreachable!("handled before engine initialization"),
        RouteAction::PipeBlock => {
            if capture_from_stdin(engine)
                .map_err(|err| format_store_write_error(&err, &engine.paths().root))?
            {
                print_capture(opts.quiet, opts.json, None);
            }
            Ok(())
        }
        RouteAction::Capture(text) => {
            let outcome = match normalize_checkbox_capture(&text) {
                Some(normalized) => {
                    let today = chrono::Local::now().date_naive();
                    let scheduled =
                        crate::adapters::dates::apply_task_scheduling(&normalized, today);
                    let checkbox = create_checkbox_ref(&scheduled);
                    engine.capture_raw_with_fallback(&checkbox)
                }
                None => engine.capture_with_fallback(&text),
            };
            match outcome {
                CaptureOutcome::Saved(note) => {
                    print_capture(opts.quiet, opts.json, Some(&note));
                    Ok(())
                }
                CaptureOutcome::Spooled { error } => {
                    Err(format_store_write_error(&error, &engine.paths().root).into())
                }
            }
        }
        RouteAction::Recall(query) => {
            if opts.open {
                open_top_result(engine, &query)?;
                return Ok(());
            }
            let results = engine.recall(
                &query,
                RecallOptions {
                    limit: 10,
                    explain: opts.explain,
                    no_index: opts.no_index,
                },
            )?;
            if results.is_empty() && !stdin_tty && !opts.json {
                let note = engine
                    .capture(&query)
                    .map_err(|err| format_store_write_error(&err, &engine.paths().root))?;
                print_capture(opts.quiet, opts.json, Some(&note));
            } else {
                print_matches(&results, opts.json, opts.verbose || opts.explain);
            }
            Ok(())
        }
        RouteAction::Block => {
            let saved = if stdin_tty {
                capture_from_editor(engine)?
            } else {
                capture_from_stdin(engine)?
            };
            if saved {
                print_capture(opts.quiet, opts.json, None);
            }
            Ok(())
        }
        RouteAction::Meet { title } => run_meet(engine, &title),
        RouteAction::Recent => {
            let results = if opts.no_index {
                engine.recent_no_index(20, 7)?
            } else {
                engine.recent(20, 7)?
            };
            print_matches(&results, opts.json, opts.verbose);
            Ok(())
        }
        RouteAction::Todo { action } => match action {
            TodoAction::List => run_list(engine, opts),
            TodoAction::Add(text) => super::todo::run_add(engine, &text, opts),
            TodoAction::Done(target) => run_done(engine, &target, opts),
        },
        RouteAction::Get { docid, context } => {
            let result = engine.get(&docid, context)?;
            if opts.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "docid": result.docid,
                        "body": result.body,
                    }))?
                );
            } else {
                println!("{}", result.body);
            }
            Ok(())
        }
        RouteAction::Open(query) => {
            open_top_result(engine, &query)?;
            Ok(())
        }
        RouteAction::Note { title } => {
            let note = engine.create_note(&title, "", Vec::new(), Vec::new())?;
            print_capture(opts.quiet, opts.json, Some(&note));
            Ok(())
        }
        RouteAction::Nodes { query } => {
            let nodes = engine.list_nodes(&query, 50)?;
            if opts.json {
                let rows: Vec<serde_json::Value> = nodes
                    .iter()
                    .map(|n| {
                        serde_json::json!({
                            "title": n.title,
                            "kind": match n.kind {
                                crate::adapters::graph::NodeKind::Zettel => "zettel",
                                crate::adapters::graph::NodeKind::Daily => "daily",
                                crate::adapters::graph::NodeKind::Virtual => "virtual",
                            },
                            "zettel_id": n.zettel_id,
                            "backlinks": n.backlink_count,
                            "path": n.path,
                        })
                    })
                    .collect();
                println!("{}", serde_json::to_string_pretty(&rows)?);
            } else if nodes.is_empty() {
                println!("no nodes");
            } else {
                for n in nodes {
                    let badge = match n.kind {
                        crate::adapters::graph::NodeKind::Zettel => "\u{25c6}",
                        _ => "\u{25cb}",
                    };
                    println!("{badge} [[{}]] ({} backlinks)", n.title, n.backlink_count);
                }
            }
            Ok(())
        }
        RouteAction::Backlinks(title) => {
            let view = engine.open_node(&title)?;
            if opts.json {
                let rows = serde_json::json!({
                    "title": view.node.title,
                    "path": view.node.path,
                    "linked": view.linked.iter().map(|b| serde_json::json!({
                        "docid": b.source_docid,
                        "source": b.source_label,
                        "line": b.source_line,
                        "parent": b.parent_text,
                        "text": b.line_text,
                        "children": b.child_lines,
                    })).collect::<Vec<_>>(),
                    "unlinked": view.unlinked.iter().map(|u| serde_json::json!({
                        "docid": u.docid,
                        "source": u.source_label,
                        "line": u.line,
                        "text": u.line_text,
                    })).collect::<Vec<_>>(),
                });
                println!("{}", serde_json::to_string_pretty(&rows)?);
            } else {
                println!("[[{}]]", view.node.title);
                if let Some(body) = view.body {
                    println!("{body}");
                }
                println!("Linked References ({})", view.linked.len());
                for b in &view.linked {
                    println!(
                        "  \u{2022} {}  {}  #{}",
                        b.source_label, b.line_text, b.source_docid
                    );
                }
                if !view.unlinked.is_empty() {
                    println!("Unlinked References ({})", view.unlinked.len());
                    for (i, u) in view.unlinked.iter().enumerate() {
                        println!("  [u{}] {}  {}", i + 1, u.source_label, u.line_text);
                    }
                }
            }
            Ok(())
        }
        RouteAction::Promote { docid, title } => {
            let receipt = engine.promote_block(&docid, title.as_deref())?;
            if opts.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "title": receipt.title,
                        "note_path": receipt.note_path,
                        "source_path": receipt.source_path,
                        "docid": receipt.note_docid,
                    }))?
                );
            } else {
                println!(
                    "\u{2713} promoted \u{2192} [[{}]] ({})",
                    receipt.title,
                    receipt.note_path.display()
                );
            }
            Ok(())
        }
        RouteAction::Flush => {
            let n = engine.flush_fallback()?;
            if opts.json {
                print_count_action("flushed", n, true);
            } else {
                println!("\u{2713} flushed {n} notes");
            }
            Ok(())
        }
        RouteAction::Doctor => {
            print_doctor(&engine.doctor()?, opts.json);
            Ok(())
        }
        RouteAction::Reindex => {
            let total = engine.reindex()?;
            print_count_action("reindexed", total, opts.json);
            Ok(())
        }
        RouteAction::Bench => {
            #[cfg(feature = "bench")]
            {
                let report = bench::run(engine, opts.json)?;
                if opts.json {
                    println!("{}", serde_json::to_string_pretty(&report)?);
                }
                bench::run_quality(engine, opts.json)?;
                Ok(())
            }
            #[cfg(not(feature = "bench"))]
            {
                let _ = opts;
                Err("bench feature is disabled in this build".into())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_parses_numeric_value() {
        let (rest, opts) = parse_args(vec!["todo".into(), "--days".into(), "60".into()]);
        assert_eq!(opts.days, Some(60));
        assert_eq!(rest, vec!["todo".to_string()]);
    }

    #[test]
    fn days_keeps_non_numeric_token_for_routing() {
        // `--days` with a non-numeric value must not swallow the following token.
        let (rest, opts) = parse_args(vec!["--days".into(), "kubernetes".into()]);
        assert_eq!(opts.days, None);
        assert_eq!(rest, vec!["kubernetes".to_string()]);
    }

    #[test]
    fn parses_home_flag_forms_and_formats_write_error_hints() {
        let (rest1, opts1) = parse_args(vec![
            "--home".into(),
            "/tmp/custom-blink".into(),
            "++".into(),
            "hello".into(),
        ]);
        assert_eq!(opts1.home, Some(PathBuf::from("/tmp/custom-blink")));
        assert_eq!(rest1, vec!["++".to_string(), "hello".to_string()]);

        let (rest2, opts2) = parse_args(vec!["--home=/tmp/eq-blink".into(), "todo".into()]);
        assert_eq!(opts2.home, Some(PathBuf::from("/tmp/eq-blink")));
        assert_eq!(rest2, vec!["todo".to_string()]);

        let err = io::Error::new(io::ErrorKind::PermissionDenied, "permission denied");
        let msg = format_store_write_error(&err, Path::new("/restricted/blink"));
        assert!(msg.contains("/restricted/blink"));
        assert!(msg.contains("blink home <writable-path>"));
        assert!(msg.contains("BLINK_HOME"));
    }
}
