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
use crate::engine::{
    Blink, CaptureOutcome, CompleteError, GraphDirection, GraphFormat, RecallOptions,
};

use super::block::{capture_from_editor, capture_from_stdin};
use super::doc::{format_json_err, run_batch, run_doc_command, CliError};
use super::ext::run_external_with_context;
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

#[derive(Default)]
pub struct CliOptions {
    pub open: bool,
    pub no_open: bool,
    pub inline: bool,
    pub port: Option<u16>,
    pub explain: bool,
    pub json: bool,
    pub verbose: bool,
    pub no_index: bool,
    pub quiet: bool,
    pub verify: bool,
    pub reset: bool,
    pub days: Option<u32>,
    pub context: Option<u32>,
    pub home: Option<PathBuf>,
    pub notebook: Option<String>,
    pub expect_rev: Option<String>,
    pub where_filters: Vec<(String, String)>,
    pub limit: Option<u32>,
    pub prefix: Option<String>,
    pub backlinks: bool,
    pub depth: Option<u32>,
    pub direction: Option<GraphDirection>,
    pub kinds: Vec<String>,
    pub format: Option<GraphFormat>,
    pub orphans: bool,
    pub dangling: bool,
    pub cycles: bool,
    pub batch: bool,
    pub stdin_json: bool,
    pub no_update_old: bool,
    pub to: Option<PathBuf>,
    pub op_id: Option<String>,
    pub op: Option<String>,
    pub actor: Option<String>,
    pub reason: Option<String>,
    pub prop_set: Vec<String>,
    pub prop_add: Vec<String>,
    pub prop_remove: Vec<String>,
    pub prop_unset: Vec<String>,
    pub unknown_flags: Vec<String>,
    pub invalid_flags: Vec<String>,
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    run_inner(args)
        .map(|_| ())
        .map_err(|err| Box::new(err) as Box<dyn std::error::Error>)
}

pub fn run_with_exit_code() -> i32 {
    let args: Vec<String> = env::args().skip(1).collect();
    let (filtered, opts) = parse_args(args.clone());
    let emit_json_err = opts.json
        || opts.batch
        || matches!(
            resolve_route(&filtered, is_stdin_tty()),
            RouteAction::Doc(ref sub) if sub.first().map(String::as_str) == Some("batch")
        );
    match run_inner(args) {
        Ok(code) => code,
        Err(err) => {
            if !err.json_emitted() {
                if emit_json_err {
                    println!("{}", format_json_err(&err, None));
                } else {
                    eprintln!("{}", err.message());
                }
            }
            err.exit_code()
        }
    }
}

fn run_inner(args: Vec<String>) -> Result<i32, CliError> {
    let (filtered, opts) = parse_args(args);
    let stdin_tty = is_stdin_tty();
    let mut action = resolve_route(&filtered, stdin_tty);
    let nb_label = opts.notebook.as_deref().unwrap_or("active");
    let is_ext = matches!(action, RouteAction::Ext { .. });
    let is_doc = matches!(action, RouteAction::Doc(_));

    if !is_ext && !opts.invalid_flags.is_empty() {
        return Err(CliError::usage(
            "blink",
            nb_label,
            format!("invalid value for flag: {}", opts.invalid_flags[0]),
        ));
    }

    if (opts.json || opts.batch || is_doc) && !is_ext && !opts.unknown_flags.is_empty() {
        return Err(CliError::usage(
            "blink",
            nb_label,
            format!("unknown flag: {}", opts.unknown_flags[0]),
        ));
    }

    if matches!(action, RouteAction::Help)
        && filtered.len() == 1
        && matches!(filtered[0].as_str(), "search" | "find")
        && (!opts.where_filters.is_empty() || opts.prefix.is_some())
    {
        action = RouteAction::Recall(String::new());
    }

    if opts.reset && !is_ext {
        match action {
            RouteAction::Home(HomeAction::Show) => {
                action = RouteAction::Home(HomeAction::Reset);
            }
            RouteAction::Home(HomeAction::Reset) => {}
            RouteAction::Home(HomeAction::Set(_)) => {
                return Err(CliError::usage(
                    "home",
                    nb_label,
                    "cannot combine --reset with a path",
                ));
            }
            _ => {
                return Err(CliError::usage(
                    "blink",
                    nb_label,
                    "--reset is only supported for `blink home`",
                ));
            }
        }
    }

    let is_doc_batch = matches!(
        &action,
        RouteAction::Doc(sub) if sub.first().map(String::as_str) == Some("batch")
    );
    if opts.batch || is_doc_batch {
        let resolved_home = resolve_blink_home_info(opts.home.as_deref()).0;
        return run_batch(resolved_home, opts.notebook.as_deref());
    }

    if opts.json && filtered.is_empty() {
        return Err(CliError::usage(
            "blink",
            nb_label,
            "--json requires a command",
        ));
    }

    if opts.json
        && (opts.open
            || matches!(
                action,
                RouteAction::Open(_)
                    | RouteAction::Meet { .. }
                    | RouteAction::Prompt
                    | RouteAction::Web
            )
            || (stdin_tty && matches!(action, RouteAction::Block)))
    {
        return Err(CliError::usage(
            "blink",
            nb_label,
            "interactive command cannot be used with --json",
        ));
    }

    match action {
        RouteAction::Help => {
            print_help();
            Ok(0)
        }
        RouteAction::AdvancedHelp => {
            print_advanced_help();
            Ok(0)
        }
        RouteAction::Version => {
            print_version();
            Ok(0)
        }
        RouteAction::Home(home_action) => {
            run_home_command(home_action, &opts)
                .map_err(|e| CliError::from_boxed("home", nb_label, e))?;
            Ok(0)
        }
        RouteAction::Prompt => {
            let home_override = opts.home.clone();
            let nb_override = opts.notebook.clone();
            let resolved_home = resolve_blink_home_info(home_override.as_deref()).0;
            if nb_override.is_some() || env::var_os("BLINK_NOTEBOOK").is_some() {
                let _ = crate::adapters::paths::AppPaths::from_home_and_notebook(
                    resolved_home.clone(),
                    nb_override.as_deref(),
                )
                .map_err(|e| CliError::from_boxed("prompt", nb_label, e.into()))?;
            }
            let nb_for_engine = nb_override.clone();
            run_prompt_lazy_with_home(home_override, nb_override, opts.inline, move || {
                Blink::with_home_and_notebook(resolved_home.clone(), nb_for_engine.as_deref())
                    .unwrap_or_else(|_| Blink::with_home(resolved_home.clone()))
            })
            .map_err(|e| CliError::from_boxed("prompt", nb_label, e))?;
            Ok(0)
        }
        RouteAction::Web => {
            let (resolved_home, _) = resolve_blink_home_info(opts.home.as_deref());
            let _ = Blink::with_home_and_notebook(resolved_home.clone(), opts.notebook.as_deref())
                .map_err(|e| CliError::from_boxed("web", nb_label, e.into()))?;
            #[cfg(feature = "web")]
            {
                crate::web::run_web_command(
                    resolved_home,
                    opts.notebook.clone(),
                    opts.port,
                    !opts.no_open,
                )
                .map_err(|e| CliError::from_boxed("web", nb_label, e))?;
                Ok(0)
            }
            #[cfg(not(feature = "web"))]
            {
                Err(CliError::usage(
                    "web",
                    nb_label,
                    "blink was built without the `web` feature",
                ))
            }
        }
        RouteAction::Ext { name, args } => {
            run_external_with_context(&name, &args, opts.home.as_deref(), opts.notebook.as_deref())
                .map_err(|e| CliError::from_boxed("ext", nb_label, e))?;
            Ok(0)
        }
        RouteAction::Doc(sub_args) => {
            let (resolved_home, _) = resolve_blink_home_info(opts.home.as_deref());
            let engine = Blink::with_home_and_notebook(resolved_home, opts.notebook.as_deref())
                .map_err(|e| CliError::from_boxed("doc", nb_label, e.into()))?;
            run_doc_command(&engine, &sub_args, &opts)?;
            Ok(0)
        }
        RouteAction::Doctor => {
            let (resolved_home, _) = resolve_blink_home_info(opts.home.as_deref());
            let engine = Blink::with_home_and_notebook(resolved_home, opts.notebook.as_deref())
                .map_err(|e| CliError::from_boxed("doctor", nb_label, e.into()))?;
            let report = if opts.verify {
                engine.doctor_verify()
            } else {
                engine.doctor()
            }
            .map_err(|e| CliError::from_boxed("doctor", nb_label, e))?;
            print_doctor(&report, opts.json);
            if report.verification.as_ref().is_some_and(|v| !v.ok) {
                Ok(1)
            } else {
                Ok(0)
            }
        }
        other => {
            let (resolved_home, _) = resolve_blink_home_info(opts.home.as_deref());
            let engine = Blink::with_home_and_notebook(resolved_home, opts.notebook.as_deref())
                .map_err(|e| CliError::from_boxed("blink", nb_label, e.into()))?;
            dispatch(&engine, other, &opts, stdin_tty)
                .map_err(|e| map_dispatch_error(&engine, e))?;
            Ok(0)
        }
    }
}

fn map_dispatch_error(engine: &Blink, err: Box<dyn std::error::Error>) -> CliError {
    let nb = engine.paths().notebook_name.as_str();
    if let Some(complete_err) = err.downcast_ref::<CompleteError>() {
        return match complete_err {
            CompleteError::NotFound => CliError::not_found("todo.done", nb, "no match"),
            CompleteError::Ambiguous(items) => CliError::ambiguous(
                "todo.done",
                nb,
                format!("ambiguous checkbox target ({} matches)", items.len()),
                Some(serde_json::json!({ "candidates": items })),
            ),
            CompleteError::Io(e) => CliError::io("todo.done", nb, e.to_string()),
        };
    }
    CliError::from_boxed("blink", nb, err)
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

pub fn parse_args(args: Vec<String>) -> (Vec<String>, CliOptions) {
    let mut opts = CliOptions::default();

    let mut filtered = Vec::new();
    let mut iter = args.into_iter().peekable();
    let record_invalid = |opts: &mut CliOptions, flag: String| {
        opts.unknown_flags.push(flag.clone());
        opts.invalid_flags.push(flag);
    };
    while let Some(a) = iter.next() {
        if a == "--" {
            filtered.extend(iter);
            break;
        }
        if let Some(raw_home) = a.strip_prefix("--home=") {
            if raw_home.trim().is_empty() {
                record_invalid(&mut opts, a);
            } else {
                opts.home = Some(expand_tilde(raw_home));
            }
            continue;
        }
        if let Some(raw_nb) = a.strip_prefix("--notebook=") {
            if raw_nb.trim().is_empty() {
                record_invalid(&mut opts, a);
            } else {
                opts.notebook = Some(raw_nb.to_string());
            }
            continue;
        }
        if let Some(raw_rev) = a.strip_prefix("--expect-rev=") {
            if raw_rev.trim().is_empty() {
                record_invalid(&mut opts, a);
            } else {
                opts.expect_rev = Some(raw_rev.to_string());
            }
            continue;
        }
        if let Some(raw_where) = a.strip_prefix("--where=") {
            match raw_where.split_once('=') {
                Some((k, v)) if !k.trim().is_empty() => {
                    opts.where_filters
                        .push((k.trim().to_string(), v.trim().to_string()));
                }
                _ => {
                    record_invalid(&mut opts, a);
                }
            }
            continue;
        }
        if let Some(raw_port) = a.strip_prefix("--port=") {
            if let Ok(p) = raw_port.parse::<u16>() {
                opts.port = Some(p);
            } else {
                record_invalid(&mut opts, a);
            }
            continue;
        }
        if let Some(raw_days) = a.strip_prefix("--days=") {
            if let Ok(n) = raw_days.parse::<u32>() {
                opts.days = Some(n);
            } else {
                record_invalid(&mut opts, a);
            }
            continue;
        }
        if let Some(raw_ctx) = a.strip_prefix("--context=") {
            if let Ok(n) = raw_ctx.parse::<u32>() {
                opts.context = Some(n);
            } else {
                record_invalid(&mut opts, a);
            }
            continue;
        }
        if let Some(raw_limit) = a.strip_prefix("--limit=") {
            if let Some(n) = raw_limit.parse::<u32>().ok().filter(|n| *n > 0) {
                opts.limit = Some(n);
            } else {
                record_invalid(&mut opts, a);
            }
            continue;
        }
        if let Some(raw_depth) = a.strip_prefix("--depth=") {
            if let Some(n) = raw_depth.parse::<u32>().ok().filter(|n| *n > 0) {
                opts.depth = Some(n);
            } else {
                record_invalid(&mut opts, a);
            }
            continue;
        }
        if let Some(raw_dir) = a.strip_prefix("--direction=") {
            if let Some(d) = GraphDirection::parse(raw_dir) {
                opts.direction = Some(d);
            } else {
                record_invalid(&mut opts, a);
            }
            continue;
        }
        if let Some(raw_kind) = a.strip_prefix("--kind=") {
            let trimmed = raw_kind.trim();
            if trimmed.is_empty() {
                record_invalid(&mut opts, a);
            } else {
                opts.kinds.push(trimmed.to_string());
            }
            continue;
        }
        if let Some(raw_fmt) = a.strip_prefix("--format=") {
            if let Some(f) = GraphFormat::parse(raw_fmt) {
                opts.format = Some(f);
            } else {
                record_invalid(&mut opts, a);
            }
            continue;
        }
        if let Some(v) = a.strip_prefix("--prefix=") {
            opts.prefix = Some(v.to_string());
            continue;
        }
        if let Some(v) = a.strip_prefix("--to=") {
            if v.trim().is_empty() {
                record_invalid(&mut opts, a);
            } else {
                opts.to = Some(PathBuf::from(v));
            }
            continue;
        }
        if let Some(v) = a.strip_prefix("--op-id=") {
            opts.op_id = Some(v.to_string());
            continue;
        }
        if let Some(v) = a.strip_prefix("--op=") {
            opts.op = Some(v.to_string());
            continue;
        }
        if let Some(v) = a.strip_prefix("--actor=") {
            opts.actor = Some(v.to_string());
            continue;
        }
        if let Some(v) = a.strip_prefix("--reason=") {
            opts.reason = Some(v.to_string());
            continue;
        }
        if let Some(v) = a.strip_prefix("--set=") {
            opts.prop_set.push(v.to_string());
            continue;
        }
        if let Some(v) = a.strip_prefix("--add=") {
            opts.prop_add.push(v.to_string());
            continue;
        }
        if let Some(v) = a.strip_prefix("--remove=") {
            opts.prop_remove.push(v.to_string());
            continue;
        }
        if let Some(v) = a.strip_prefix("--unset=") {
            opts.prop_unset.push(v.to_string());
            continue;
        }

        match a.as_str() {
            "--open" => opts.open = true,
            "--no-open" => opts.no_open = true,
            "--inline" => opts.inline = true,
            "--port" => {
                if let Some(p) = iter.peek().and_then(|v| v.parse::<u16>().ok()) {
                    opts.port = Some(p);
                    iter.next();
                } else {
                    record_invalid(&mut opts, a);
                }
            }
            "--explain" => opts.explain = true,
            "--json" => opts.json = true,
            "--verbose" | "-v" => opts.verbose = true,
            "--no-index" => opts.no_index = true,
            "-q" | "--quiet" => opts.quiet = true,
            "--verify" => opts.verify = true,
            "--reset" => opts.reset = true,
            "--backlinks" => opts.backlinks = true,
            "--orphans" => opts.orphans = true,
            "--dangling" => opts.dangling = true,
            "--cycles" => opts.cycles = true,
            "--batch" => opts.batch = true,
            "--stdin" => opts.stdin_json = true,
            "--no-update-old" => opts.no_update_old = true,
            "--days" => {
                // Leave non-numeric tokens in place so callers/tests inspecting `filtered` see them,
                // while `run_inner` still rejects the invalid flag value.
                if let Some(n) = iter.peek().and_then(|v| v.parse::<u32>().ok()) {
                    opts.days = Some(n);
                    iter.next();
                } else {
                    record_invalid(&mut opts, a);
                }
            }
            "--context" => {
                if let Some(n) = iter.peek().and_then(|v| v.parse::<u32>().ok()) {
                    opts.context = Some(n);
                    iter.next();
                } else {
                    record_invalid(&mut opts, a);
                }
            }
            "--limit" => {
                if let Some(n) = iter
                    .peek()
                    .and_then(|v| v.parse::<u32>().ok())
                    .filter(|n| *n > 0)
                {
                    opts.limit = Some(n);
                    iter.next();
                } else {
                    record_invalid(&mut opts, a);
                }
            }
            "--direction" => {
                if let Some(d) = iter
                    .peek()
                    .filter(|v| !v.starts_with("--"))
                    .and_then(|v| GraphDirection::parse(v))
                {
                    opts.direction = Some(d);
                    iter.next();
                } else {
                    record_invalid(&mut opts, a);
                }
            }
            "--kind" => {
                if let Some(next_val) = iter
                    .peek()
                    .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                    .cloned()
                {
                    opts.kinds.push(next_val.trim().to_string());
                    iter.next();
                } else {
                    record_invalid(&mut opts, a);
                }
            }
            "--format" => {
                if let Some(f) = iter
                    .peek()
                    .filter(|v| !v.starts_with("--"))
                    .and_then(|v| GraphFormat::parse(v))
                {
                    opts.format = Some(f);
                    iter.next();
                } else {
                    record_invalid(&mut opts, a);
                }
            }
            "--depth" => {
                if let Some(n) = iter
                    .peek()
                    .and_then(|v| v.parse::<u32>().ok())
                    .filter(|n| *n > 0)
                {
                    opts.depth = Some(n);
                    iter.next();
                } else {
                    record_invalid(&mut opts, a);
                }
            }
            "--home" => {
                if let Some(next_val) = iter
                    .peek()
                    .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                {
                    opts.home = Some(expand_tilde(next_val));
                    iter.next();
                } else {
                    record_invalid(&mut opts, a);
                }
            }
            "--notebook" => {
                if let Some(next_val) = iter
                    .peek()
                    .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                {
                    opts.notebook = Some(next_val.clone());
                    iter.next();
                } else {
                    record_invalid(&mut opts, a);
                }
            }
            "--expect-rev" => {
                if let Some(next_val) = iter
                    .peek()
                    .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                {
                    opts.expect_rev = Some(next_val.clone());
                    iter.next();
                } else {
                    record_invalid(&mut opts, a);
                }
            }
            "--where" => {
                if let Some(next_val) = iter
                    .peek()
                    .filter(|v| !v.starts_with("--"))
                    .and_then(|v| v.split_once('='))
                    .filter(|(k, _)| !k.trim().is_empty())
                {
                    opts.where_filters
                        .push((next_val.0.trim().to_string(), next_val.1.trim().to_string()));
                    iter.next();
                } else {
                    record_invalid(&mut opts, a);
                }
            }
            "--prefix" => {
                if let Some(next_val) = iter.peek().filter(|v| !v.starts_with("--")).cloned() {
                    opts.prefix = Some(next_val);
                    iter.next();
                } else {
                    record_invalid(&mut opts, a);
                }
            }
            "--to" => {
                if let Some(next_val) = iter
                    .peek()
                    .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                {
                    opts.to = Some(PathBuf::from(next_val));
                    iter.next();
                } else {
                    record_invalid(&mut opts, a);
                }
            }
            "--op-id" => {
                if let Some(next_val) = iter.peek().filter(|v| !v.starts_with("--")).cloned() {
                    opts.op_id = Some(next_val);
                    iter.next();
                } else {
                    record_invalid(&mut opts, a);
                }
            }
            "--op" => {
                if let Some(next_val) = iter.peek().filter(|v| !v.starts_with("--")).cloned() {
                    opts.op = Some(next_val);
                    iter.next();
                } else {
                    record_invalid(&mut opts, a);
                }
            }
            "--actor" => {
                if let Some(next_val) = iter.peek().filter(|v| !v.starts_with("--")).cloned() {
                    opts.actor = Some(next_val);
                    iter.next();
                } else {
                    record_invalid(&mut opts, a);
                }
            }
            "--reason" => {
                if let Some(next_val) = iter.peek().filter(|v| !v.starts_with("--")).cloned() {
                    opts.reason = Some(next_val);
                    iter.next();
                } else {
                    record_invalid(&mut opts, a);
                }
            }
            "--set" => {
                if let Some(next_val) = iter.peek().filter(|v| !v.starts_with("--")).cloned() {
                    opts.prop_set.push(next_val);
                    iter.next();
                } else {
                    record_invalid(&mut opts, a);
                }
            }
            "--add" => {
                if let Some(next_val) = iter.peek().filter(|v| !v.starts_with("--")).cloned() {
                    opts.prop_add.push(next_val);
                    iter.next();
                } else {
                    record_invalid(&mut opts, a);
                }
            }
            "--remove" => {
                if let Some(next_val) = iter.peek().filter(|v| !v.starts_with("--")).cloned() {
                    opts.prop_remove.push(next_val);
                    iter.next();
                } else {
                    record_invalid(&mut opts, a);
                }
            }
            "--unset" => {
                if let Some(next_val) = iter.peek().filter(|v| !v.starts_with("--")).cloned() {
                    opts.prop_unset.push(next_val);
                    iter.next();
                } else {
                    record_invalid(&mut opts, a);
                }
            }
            _ => {
                if a.starts_with("--")
                    && a.len() > 2
                    && !matches!(a.as_str(), "--help" | "--version")
                {
                    opts.unknown_flags.push(a.clone());
                }
                filtered.push(a);
                if filtered.len() == 2 && filtered[0] == "ext" {
                    filtered.extend(iter);
                    break;
                }
            }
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
        | RouteAction::Web
        | RouteAction::Ext { .. }
        | RouteAction::Doc(_)
        | RouteAction::Doctor => unreachable!("handled before dispatch"),
        RouteAction::PipeBlock => {
            if let Some(note) = capture_from_stdin(engine)
                .map_err(|err| format_store_write_error(&err, &engine.paths().root))?
            {
                print_capture(opts.quiet, opts.json, Some(&note));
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
            if !opts.where_filters.is_empty() || opts.prefix.is_some() {
                let query_opt = Some(query.as_str()).filter(|s| !s.trim().is_empty());
                let docs = engine.query_docs(
                    query_opt,
                    &opts.where_filters,
                    opts.prefix.as_deref(),
                    opts.limit.unwrap_or(10),
                )?;
                if opts.json {
                    println!(
                        "{}",
                        serde_json::to_string(&serde_json::json!({
                            "schema_version": 1,
                            "ok": true,
                            "command": "search",
                            "notebook": engine.paths().notebook_name,
                            "content_trust": "untrusted",
                            "data": { "results": docs },
                        }))?
                    );
                } else if docs.is_empty() {
                    println!("no matches");
                } else {
                    for d in docs {
                        println!("{}  {}", d.rel_path, d.title);
                    }
                }
                return Ok(());
            }
            let results = engine.recall(
                &query,
                RecallOptions {
                    limit: opts.limit.unwrap_or(10),
                    explain: opts.explain,
                    no_index: opts.no_index,
                },
            )?;
            print_matches(&results, opts.json, opts.verbose || opts.explain);
            if results.is_empty() && !opts.json {
                // Hints go to stderr so scripts reading stdout see only results.
                let suggestion = if opts.no_index {
                    None
                } else {
                    engine.suggest_query(&query)
                };
                if let Some(better) = suggestion {
                    eprintln!("did you mean: blink search {better}");
                } else if stdin_tty {
                    eprintln!("(searched your notes; to save this instead: blink ++ {query})");
                }
            }
            Ok(())
        }
        RouteAction::Block => {
            let saved = if stdin_tty {
                capture_from_editor(engine)?
            } else {
                capture_from_stdin(engine)?
            };
            if let Some(note) = saved {
                print_capture(opts.quiet, opts.json, Some(&note));
            }
            Ok(())
        }
        RouteAction::Meet { title } => run_meet(engine, &title),
        RouteAction::Recent => {
            let limit = opts.limit.unwrap_or(20);
            let days = opts.days.unwrap_or(7);
            let results = if opts.no_index {
                engine.recent_no_index(limit, days)?
            } else {
                engine.recent(limit, days)?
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
            let result = engine.get(&docid, opts.context.unwrap_or(context))?;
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
            let nodes = engine.list_nodes(&query, opts.limit.unwrap_or(50))?;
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

    #[test]
    fn parses_web_port_and_no_open_flags() {
        let (rest1, opts1) = parse_args(vec![
            "web".into(),
            "--port".into(),
            "4500".into(),
            "--no-open".into(),
        ]);
        assert_eq!(rest1, vec!["web".to_string()]);
        assert_eq!(opts1.port, Some(4500));
        assert!(opts1.no_open);
        assert!(opts1.unknown_flags.is_empty());

        let (rest2, opts2) = parse_args(vec!["serve".into(), "--port=8080".into()]);
        assert_eq!(rest2, vec!["serve".to_string()]);
        assert_eq!(opts2.port, Some(8080));
        assert!(!opts2.no_open);

        let (_rest3, opts3) = parse_args(vec!["web".into(), "--port".into(), "0".into()]);
        assert_eq!(opts3.port, Some(0));
        assert!(opts3.unknown_flags.is_empty());
        assert!(opts3.invalid_flags.is_empty());

        let (_rest4, opts4) = parse_args(vec!["web".into(), "--port".into(), "abc".into()]);
        assert_eq!(opts4.port, None);
        assert_eq!(opts4.invalid_flags, vec!["--port".to_string()]);
    }
}
