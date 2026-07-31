use std::io::{self, BufRead, Write};

use crate::engine::session;
use crate::engine::{apply_session_line, Blink, RecallOptions, SessionAction};
use crate::retrieval::checkbox::{create_checkbox_ref, normalize_checkbox_capture};

use super::output::{print_capture, print_matches};

pub fn run_prompt(engine: &Blink) -> Result<(), Box<dyn std::error::Error>> {
    check_recovery(engine)?;
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    writeln!(stdout, "\u{203a}")?;
    stdout.flush()?;

    for line in stdin.lock().lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            write!(stdout, "\u{203a} ")?;
            stdout.flush()?;
            continue;
        }

        if trimmed == "/quit" || trimmed == "/q" {
            break;
        }

        if trimmed == "/help" {
            writeln!(stdout, "/search <q> · capture text · /quit")?;
            write!(stdout, "\u{203a} ")?;
            stdout.flush()?;
            continue;
        }

        if let Some(query) = trimmed.strip_prefix("/search ") {
            let results = engine.recall(
                query,
                RecallOptions {
                    limit: 10,
                    ..Default::default()
                },
            )?;
            print_matches(&results, false, false);
            write!(stdout, "\u{203a} ")?;
            stdout.flush()?;
            continue;
        }

        if let Some(normalized) = normalize_checkbox_capture(trimmed) {
            engine.capture_raw(&create_checkbox_ref(&normalized))?;
            print_capture(false, false, None);
        } else {
            let results = engine.recall(
                trimmed,
                RecallOptions {
                    limit: 3,
                    ..Default::default()
                },
            )?;
            if !results.is_empty() {
                print_matches(&results, false, false);
            } else {
                engine.capture(trimmed)?;
                print_capture(false, false, None);
            }
        }

        write!(stdout, "\u{203a} ")?;
        stdout.flush()?;
    }
    Ok(())
}

pub fn run_meet(engine: &Blink, title: &str) -> Result<(), Box<dyn std::error::Error>> {
    check_recovery(engine)?;
    let mut ctx = engine.begin_session(title.to_string())?;
    let stdin = io::stdin();
    eprintln!("session · /end to save · /help");

    for line in stdin.lock().lines() {
        let line = line?;
        match apply_session_line(&mut ctx, &line) {
            SessionAction::Continue => {
                ctx.persist_recovery()?;
            }
            SessionAction::End => {
                if !ctx.cancelled && !ctx.buffer.is_empty() {
                    engine.save_session(&ctx)?;
                    ctx.clear_recovery()?;
                    print_capture(false, false, None);
                }
                break;
            }
            SessionAction::Cancel => {
                ctx.clear_recovery()?;
                eprintln!("cancelled");
                break;
            }
            SessionAction::Message(msg) => eprintln!("{msg}"),
            SessionAction::Unknown(msg) => eprintln!("{msg}"),
        }
    }
    Ok(())
}

fn check_recovery(engine: &Blink) -> Result<(), Box<dyn std::error::Error>> {
    let files = session::list_recovery_files(engine.paths())?;
    for file in files {
        eprintln!("recovery: {} (re-run with blink doctor)", file.display());
    }
    let _ = engine.recover_sessions()?;
    Ok(())
}
