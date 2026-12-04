use std::io::{self, BufRead};

use crate::adapters::session;
use crate::engine::{apply_session_line, Blink, SessionAction};

use super::output::print_capture;
use super::repl;

#[allow(dead_code)]
pub fn run_prompt(engine: &Blink) -> Result<(), Box<dyn std::error::Error>> {
    let cloned = engine.clone();
    repl::run_prompt_lazy(move || cloned)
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
            SessionAction::Updated(msg) => {
                ctx.persist_recovery()?;
                eprintln!("{msg}");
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
