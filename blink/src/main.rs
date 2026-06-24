use std::env;
use std::process;

use blink::bench;
use blink::capture::append::append_entry;
use blink::capture::block::{capture_from_editor, capture_from_stdin, is_stdin_tty};
use blink::capture::fallback::{enqueue_fallback, flush_fallback};
use blink::cli::doctor::{run as doctor_run, run_reindex};
use blink::cli::output::{print_advanced_help, print_capture, print_help, print_matches};
use blink::cli::prompt::{run_meet, run_prompt};
use blink::cli::route::{resolve_route, RouteAction};
use blink::retrieval;
use blink::storage::paths::Paths;

fn main() {
    if let Err(err) = run() {
        eprintln!("{}", err);
        process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let paths = Paths::new();
    let args: Vec<String> = env::args().skip(1).collect();

    let mut open_flag = false;
    let mut explain = false;
    let mut json = false;
    let mut verbose = false;
    let mut no_index = false;
    let mut quiet = false;

    let filtered: Vec<String> = args
        .iter()
        .filter(|a| {
            match a.as_str() {
                "--open" => {
                    open_flag = true;
                    false
                }
                "--explain" => {
                    explain = true;
                    false
                }
                "--json" => {
                    json = true;
                    false
                }
                "--verbose" | "-v" => {
                    verbose = true;
                    false
                }
                "--no-index" => {
                    no_index = true;
                    false
                }
                "-q" | "--quiet" => {
                    quiet = true;
                    false
                }
                _ => true,
            }
        })
        .cloned()
        .collect();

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
        RouteAction::Prompt => run_prompt(&paths),
        RouteAction::PipeBlock => {
            if let Some(note) = capture_from_stdin(&paths)? {
                let _ = note;
                print_capture(quiet);
            }
            Ok(())
        }
        RouteAction::Capture(text) => {
            match append_entry(&paths, &text) {
                Ok(_) => print_capture(quiet),
                Err(e) => {
                    let _ = enqueue_fallback(&paths, &text);
                    return Err(e.into());
                }
            }
            Ok(())
        }
        RouteAction::Recall(query) => {
            if open_flag {
                retrieval::get::open_top_result(&paths, &query)?;
                return Ok(());
            }
            let results = retrieval::engine::search(&paths, &query, 10, explain, no_index)?;
            if results.is_empty() && !stdin_tty && !json {
                // hotkey path: no match → capture
                append_entry(&paths, &query)?;
                print_capture(quiet);
            } else {
                print_matches(&results, json, verbose || explain);
            }
            Ok(())
        }
        RouteAction::Block => {
            let note = if stdin_tty {
                capture_from_editor(&paths)?
            } else {
                capture_from_stdin(&paths)?
            };
            if note.is_some() {
                print_capture(quiet);
            }
            Ok(())
        }
        RouteAction::Meet { title } => run_meet(&paths, &title),
        RouteAction::Recent => {
            let results = retrieval::recent::recent(&paths, 20, 7)?;
            print_matches(&results, json, verbose);
            Ok(())
        }
        RouteAction::Get { docid, context } => {
            let text = retrieval::get::get_by_docid(&paths, &docid, context)?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "docid": docid,
                        "body": text,
                    }))?
                );
            } else {
                println!("{text}");
            }
            Ok(())
        }
        RouteAction::Open(query) => {
            retrieval::get::open_top_result(&paths, &query)?;
            Ok(())
        }
        RouteAction::Flush => {
            let n = flush_fallback(&paths)?;
            println!("\u{2713} flushed {n} notes");
            Ok(())
        }
        RouteAction::Doctor => doctor_run(&paths),
        RouteAction::Reindex => run_reindex(&paths),
        RouteAction::Embed => blink::embed::run_embed(&paths),
        RouteAction::Bench => {
            bench::run(&paths)?;
            bench::run_quality(&paths)?;
            Ok(())
        }
    }
}
