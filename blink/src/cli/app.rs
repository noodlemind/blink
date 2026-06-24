use std::env;

use crate::bench;
use crate::embed;
use crate::engine::{Blink, CaptureOutcome, RecallOptions};

use super::block::{capture_from_editor, capture_from_stdin};
use super::doctor::print_doctor;
use super::io::is_stdin_tty;
use super::open::open_top_result;
use super::output::{print_advanced_help, print_capture, print_help, print_matches};
use super::prompt::{run_meet, run_prompt};
use super::route::{resolve_route, RouteAction};

pub struct CliOptions {
    pub open: bool,
    pub explain: bool,
    pub json: bool,
    pub verbose: bool,
    pub no_index: bool,
    pub quiet: bool,
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let engine = Blink::new();
    let args: Vec<String> = env::args().skip(1).collect();
    let (filtered, opts) = parse_args(args);
    let stdin_tty = is_stdin_tty();
    let action = resolve_route(&filtered, stdin_tty);

    dispatch(&engine, action, &opts, stdin_tty)
}

fn parse_args(args: Vec<String>) -> (Vec<String>, CliOptions) {
    let mut opts = CliOptions {
        open: false,
        explain: false,
        json: false,
        verbose: false,
        no_index: false,
        quiet: false,
    };

    let filtered: Vec<String> = args
        .into_iter()
        .filter(|a| {
            match a.as_str() {
                "--open" => {
                    opts.open = true;
                    false
                }
                "--explain" => {
                    opts.explain = true;
                    false
                }
                "--json" => {
                    opts.json = true;
                    false
                }
                "--verbose" | "-v" => {
                    opts.verbose = true;
                    false
                }
                "--no-index" => {
                    opts.no_index = true;
                    false
                }
                "-q" | "--quiet" => {
                    opts.quiet = true;
                    false
                }
                _ => true,
            }
        })
        .collect();

    (filtered, opts)
}

fn dispatch(
    engine: &Blink,
    action: RouteAction,
    opts: &CliOptions,
    stdin_tty: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    match action {
        RouteAction::Help => {
            print_help();
            Ok(())
        }
        RouteAction::AdvancedHelp => {
            print_advanced_help();
            Ok(())
        }
        RouteAction::Prompt => run_prompt(engine),
        RouteAction::PipeBlock => {
            if capture_from_stdin(engine)? {
                print_capture(opts.quiet);
            }
            Ok(())
        }
        RouteAction::Capture(text) => match engine.capture_with_fallback(&text) {
            CaptureOutcome::Saved(_) => {
                print_capture(opts.quiet);
                Ok(())
            }
            CaptureOutcome::Spooled { error } => Err(error.into()),
        },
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
                engine.capture(&query)?;
                print_capture(opts.quiet);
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
                print_capture(opts.quiet);
            }
            Ok(())
        }
        RouteAction::Meet { title } => run_meet(engine, &title),
        RouteAction::Recent => {
            let results = engine.recent(20, 7)?;
            print_matches(&results, opts.json, opts.verbose);
            Ok(())
        }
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
            println!("\u{2713} flushed {n} notes");
            Ok(())
        }
        RouteAction::Doctor => {
            print_doctor(&engine.doctor()?);
            Ok(())
        }
        RouteAction::Reindex => {
            let total = engine.reindex()?;
            println!("\u{2713} reindexed {total} entries");
            Ok(())
        }
        RouteAction::Embed => embed::run_embed(engine.paths()),
        RouteAction::Bench => {
            bench::run(engine)?;
            bench::run_quality(engine)?;
            Ok(())
        }
    }
}
