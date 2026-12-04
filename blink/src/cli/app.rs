use std::env;

#[cfg(feature = "bench")]
use crate::bench;
use crate::adapters::checkbox::{create_checkbox_ref, normalize_checkbox_capture};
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
use super::repl::run_prompt_lazy;
use super::route::{resolve_route, RouteAction, TodoAction};
use super::todo::{run_done, run_list};

pub struct CliOptions {
    pub open: bool,
    pub explain: bool,
    pub json: bool,
    pub verbose: bool,
    pub no_index: bool,
    pub quiet: bool,
    pub days: Option<u32>,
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
        RouteAction::Prompt => run_prompt_lazy(Blink::new),
        RouteAction::Ext { name, args } => run_external(&name, &args),
        other => {
            let engine = Blink::new();
            dispatch(&engine, other, &opts, stdin_tty)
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
    };

    let mut filtered = Vec::new();
    let mut iter = args.into_iter().peekable();
    while let Some(a) = iter.next() {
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
        | RouteAction::Prompt
        | RouteAction::Ext { .. } => unreachable!("handled before engine initialization"),
        RouteAction::PipeBlock => {
            if capture_from_stdin(engine)? {
                print_capture(opts.quiet, opts.json, None);
            }
            Ok(())
        }
        RouteAction::Capture(text) => {
            let outcome = match normalize_checkbox_capture(&text) {
                Some(normalized) => {
                    let checkbox = create_checkbox_ref(&normalized);
                    engine.capture_raw_with_fallback(&checkbox)
                }
                None => engine.capture_with_fallback(&text),
            };
            match outcome {
                CaptureOutcome::Saved(note) => {
                    print_capture(opts.quiet, opts.json, Some(&note));
                    Ok(())
                }
                CaptureOutcome::Spooled { error } => Err(error.into()),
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
                let note = engine.capture(&query)?;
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
            let results = engine.recent(20, 7)?;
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
}
