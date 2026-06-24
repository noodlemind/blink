use std::process;

use blink::cli;

fn main() {
    if let Err(err) = cli::run() {
        eprintln!("{}", err);
        process::exit(1);
    }
}
