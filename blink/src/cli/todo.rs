use crate::adapters::checkbox::{create_checkbox_ref, normalize_checkbox_capture};
use crate::engine::{Blink, CaptureOutcome, CheckboxListOptions};

use super::app::CliOptions;
use super::output::{print_ambiguous_checkboxes, print_capture, print_checkboxes};

pub fn run_add(
    engine: &Blink,
    text: &str,
    opts: &CliOptions,
) -> Result<(), Box<dyn std::error::Error>> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("task text cannot be empty".into());
    }
    let today = chrono::Local::now().date_naive();
    let scheduled = crate::adapters::dates::apply_task_scheduling(trimmed, today);
    let checkbox =
        normalize_checkbox_capture(&scheduled).unwrap_or_else(|| format!("- [ ] {scheduled}"));
    let checkbox = create_checkbox_ref(&checkbox);
    match engine.capture_raw_with_fallback(&checkbox) {
        CaptureOutcome::Saved(note) => {
            print_capture(opts.quiet, opts.json, Some(&note));
            Ok(())
        }
        CaptureOutcome::Spooled { error } => {
            Err(super::app::format_store_write_error(&error, &engine.paths().root).into())
        }
    }
}

pub fn run_list(engine: &Blink, opts: &CliOptions) -> Result<(), Box<dyn std::error::Error>> {
    let list_opts = CheckboxListOptions {
        limit: opts.limit.unwrap_or(50),
        days: opts.days.unwrap_or(30),
    };
    let items = engine.list_open_checkboxes(list_opts)?;
    print_checkboxes(&items, opts.json, opts.verbose);
    Ok(())
}

pub fn run_done(
    engine: &Blink,
    target: &str,
    opts: &CliOptions,
) -> Result<(), Box<dyn std::error::Error>> {
    match engine.complete_checkbox(target) {
        Ok(()) => {
            print_capture(opts.quiet, opts.json, None);
            Ok(())
        }
        Err(err) => {
            // Ambiguity is the exceptional case where refs must be visible even
            // without --verbose; otherwise the user is told to use a ref that
            // the command did not reveal.
            if let crate::engine::CompleteError::Ambiguous(items) = &err {
                if !opts.json {
                    print_ambiguous_checkboxes(items);
                }
            }
            Err(err.into())
        }
    }
}
