use std::io::{self, BufRead, Write};

use crate::capture::append::append_entry;
use crate::capture::session::{
    apply_session_line, list_recovery_files, recover_session, save_session, SessionAction,
    SessionContext,
};
use crate::cli::output::{print_capture, print_matches};
use crate::storage::paths::Paths;

pub fn run_prompt(paths: &Paths) -> Result<(), Box<dyn std::error::Error>> {
    check_recovery(paths)?;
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
            let results = crate::retrieval::engine::search(paths, query, 10, false, false)?;
            print_matches(&results, false, false);
            write!(stdout, "\u{203a} ")?;
            stdout.flush()?;
            continue;
        }

        // try recall first for bare words in prompt
        let results = crate::retrieval::engine::search(paths, trimmed, 3, false, false)?;
        if !results.is_empty() {
            print_matches(&results, false, false);
        } else {
            append_entry(paths, trimmed)?;
            print_capture(false);
        }

        write!(stdout, "\u{203a} ")?;
        stdout.flush()?;
    }
    Ok(())
}

pub fn run_meet(paths: &Paths, title: &str) -> Result<(), Box<dyn std::error::Error>> {
    check_recovery(paths)?;
    let mut ctx = SessionContext::new(paths, title.to_string())?;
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
                    save_session(paths, &ctx)?;
                    ctx.clear_recovery()?;
                    print_capture(false);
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

fn check_recovery(paths: &Paths) -> Result<(), Box<dyn std::error::Error>> {
    let files = list_recovery_files(paths)?;
    for file in files {
        eprintln!("recovery: {} (re-run with blink doctor)", file.display());
        let _ = recover_session(paths, &file, "Recovered session");
    }
    Ok(())
}
