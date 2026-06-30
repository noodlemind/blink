use crate::engine::{Blink, CheckboxListOptions};

use super::output::{print_ambiguous_checkboxes, print_capture, print_checkboxes};
use super::app::CliOptions;

pub fn run_list(engine: &Blink, opts: &CliOptions) -> Result<(), Box<dyn std::error::Error>> {
    let list_opts = CheckboxListOptions {
        limit: 50,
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
            // On an ambiguous label, optionally surface the candidate #refs; the
            // error itself is returned so the top-level handler sets the exit code.
            if opts.verbose && matches!(err, crate::engine::CompleteError::Ambiguous(_)) {
                let items = engine.ambiguous_matches(target);
                print_ambiguous_checkboxes(&items, opts.json);
            }
            Err(err.into())
        }
    }
}
