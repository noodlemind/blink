use std::fs;
use std::path::PathBuf;
use std::process::Command;

use crate::retrieval::checkbox::hide_checkbox_ref;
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
        .arg("--null")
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
    // --null makes the filename boundary unambiguous for Windows drive letters.
    let (path, match_data) = line.split_once('\0')?;
    let (line_no, content) = match_data.split_once(':')?;
    let line_no: u32 = line_no.parse().ok()?;
    let content = hide_checkbox_ref(content);
    Some(SearchResult {
        display: content,
        docid: String::new(),
        path: path.to_string(),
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
                    display: hide_checkbox_ref(line),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_windows_paths_and_colons_in_content() {
        let line = concat!(r"C:\notes\2026-07-31.md", "\0", "3:meet at 10:30");
        let result = parse_rg_line(line).unwrap();

        assert_eq!(result.path, r"C:\notes\2026-07-31.md");
        assert_eq!(result.line_start, 3);
        assert_eq!(result.display, "meet at 10:30");
    }
}
