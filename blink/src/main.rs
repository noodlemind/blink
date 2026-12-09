use std::process;

use blink::cli;

fn main() {
    process::exit(cli::run_with_exit_code());
}
