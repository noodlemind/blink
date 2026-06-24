use std::fs;
use std::path::Path;
use std::process::Command;

use crate::index::reindex::flush_queue_to_store;
use crate::index::store::Store;
use crate::retrieval::engine::search as fts_search;
use crate::storage::paths::Paths;

pub fn get_by_docid(
    paths: &Paths,
    docid: &str,
    context: u32,
) -> Result<String, Box<dyn std::error::Error>> {
    let _ = flush_queue_to_store(paths)?;
    let store = Store::open(&paths.index_db())?;
    let id = docid.trim_start_matches('#');
    let doc = store
        .get_by_docid(id)?
        .ok_or_else(|| format!("no entry for #{id}"))?;

    let content = fs::read_to_string(&doc.path)?;
    let lines: Vec<&str> = content.lines().collect();
    let start = (doc.line_start as usize).saturating_sub(1);
    let end = (doc.line_end as usize).min(lines.len());
    let ctx_start = start.saturating_sub(context as usize);
    let ctx_end = (end + context as usize).min(lines.len());

    Ok(lines[ctx_start..ctx_end].join("\n"))
}

pub fn open_top_result(paths: &Paths, query: &str) -> Result<(), Box<dyn std::error::Error>> {
    let results = fts_search(paths, query, 1, false, false)?;
    let Some(top) = results.first() else {
        eprintln!("no matches");
        std::process::exit(1);
    };
    open_at_line(&top.path, top.line_start)
}

pub fn open_at_line(path: &str, line: u32) -> Result<(), Box<dyn std::error::Error>> {
    let editor = std::env::var("EDITOR").unwrap_or_else(|_| {
        if cfg!(windows) {
            "notepad".into()
        } else {
            "vi".into()
        }
    });

    let path = Path::new(path);
    if !path.exists() {
        return Err(format!("file not found: {}", path.display()).into());
    }

    if editor.contains("vi") || editor == "vim" || editor == "nvim" {
        let status = Command::new(&editor)
            .arg(format!("+{line}"))
            .arg(path)
            .status()?;
        if !status.success() {
            return Err("editor exited with error".into());
        }
    } else {
        let content = fs::read_to_string(path)?;
        let lines: Vec<&str> = content.lines().collect();
        let start = (line as usize).saturating_sub(1);
        let snippet: String = lines
            .get(start..)
            .unwrap_or(&[])
            .iter()
            .take(20)
            .copied()
            .collect::<Vec<_>>()
            .join("\n");
        println!("{snippet}");
        eprintln!("(set EDITOR=vim for line jump)");
    }
    Ok(())
}
