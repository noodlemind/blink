use std::env;
use std::path::PathBuf;
use std::process;

use blink_core::markdown::parse_entries;
use blink_core::{MarkdownSubstrate, ReadPort, ReadRequest};

fn main() {
    let notebook = env::var("BLINK_NOTEBOOK")
        .ok()
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            blink_core::paths::resolve_blink_home()
                .join("notebooks")
                .join("active")
        });

    let substrate = MarkdownSubstrate::from_notebook_dir(notebook);
    let files = match substrate.list_files(None) {
        Ok(f) => f,
        Err(err) => {
            eprintln!("blink-ext-stats: {err}");
            process::exit(1);
        }
    };

    let mut entries = 0usize;
    for file in &files {
        if let Ok(res) = substrate.read(&ReadRequest::file(file)) {
            entries += parse_entries(&res.body, file).len();
        }
    }

    println!("files={} entries={}", files.len(), entries);
}
