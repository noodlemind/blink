use std::fs;
use std::path::PathBuf;
use std::process::Command;

use crate::retrieval::search::SearchResult;
use crate::storage::paths::Paths;

pub fn search(
    paths: &Paths,
    query: &str,
    limit: u32,
) -> Result<Vec<SearchResult>, Box<dyn std::error::Error>> {
    let notebook = &paths.active_notebook;
    let output = Command::new("rg")
        .arg("--line-number")
        .arg("--no-heading")
        .arg("--max-count")
        .arg(limit.to_string())
        .arg(query)
        .arg(notebook)
        .output();

    match output {
        Ok(out) if out.status.success() || !out.stdout.is_empty() => {
            let text = String::from_utf8_lossy(&out.stdout);
            let mut results = Vec::new();
            for line in text.lines().take(limit as usize) {
                if let Some(result) = parse_rg_line(line) {
                    results.push(result);
                }
            }
            Ok(results)
        }
        _ => {
            // fallback: simple grep through md files
            grep_fallback(notebook, query, limit)
        }
    }
}

fn parse_rg_line(line: &str) -> Option<SearchResult> {
    // path:line:content
    let mut parts = line.splitn(3, ':');
    let path = parts.next()?.to_string();
    let line_no: u32 = parts.next()?.parse().ok()?;
    let content = parts.next().unwrap_or("").to_string();
    Some(SearchResult {
        display: content,
        docid: String::new(),
        path,
        line_start: line_no,
        line_end: line_no,
        score: 0.0,
        body: String::new(),
    })
}

fn grep_fallback(
    notebook: &PathBuf,
    query: &str,
    limit: u32,
) -> Result<Vec<SearchResult>, Box<dyn std::error::Error>> {
    let q = query.to_lowercase();
    let mut results = Vec::new();
    let mut files: Vec<PathBuf> = fs::read_dir(notebook)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "md"))
        .collect();
    files.sort();

    'outer: for file in files {
        let content = fs::read_to_string(&file)?;
        for (i, line) in content.lines().enumerate() {
            if line.to_lowercase().contains(&q) {
                results.push(SearchResult {
                    display: line.to_string(),
                    docid: String::new(),
                    path: file.to_string_lossy().to_string(),
                    line_start: (i + 1) as u32,
                    line_end: (i + 1) as u32,
                    score: 0.0,
                    body: String::new(),
                });
                if results.len() >= limit as usize {
                    break 'outer;
                }
            }
        }
    }
    Ok(results)
}
