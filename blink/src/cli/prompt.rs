use std::io::{self, BufRead};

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
    let mut finished = false;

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
                finished = true;
                break;
            }
            SessionAction::Cancel => {
                ctx.clear_recovery()?;
                eprintln!("cancelled");
                finished = true;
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

    // Ctrl-D / closed stdin: keep a non-empty session instead of dropping it.
    if !finished && !ctx.cancelled && !ctx.buffer.is_empty() {
        engine.save_session(&ctx)?;
        ctx.clear_recovery()?;
        print_capture(false, false, None);
    } else if !finished {
        ctx.clear_recovery()?;
    }

    Ok(())
}

fn check_recovery(engine: &Blink) -> Result<(), Box<dyn std::error::Error>> {
    let restored = engine.recover_sessions()?;
    if restored == 1 {
        eprintln!("recovered 1 crashed session");
    } else if restored > 1 {
        eprintln!("recovered {restored} crashed sessions");
    }
    Ok(())
}
