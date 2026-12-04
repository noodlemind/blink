use std::path::Path;
use std::process::Command;

use blink_core::{FindPort, FindQuery};

use crate::adapters::checkbox::hide_checkbox_ref;
use crate::engine::types::SearchResult;

pub fn search(
    notebook: &Path,
    finder: &dyn FindPort,
    query: &str,
    limit: u32,
) -> Result<Vec<SearchResult>, Box<dyn std::error::Error>> {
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
            let hits = finder.find(&FindQuery::text(query, limit))?;
            Ok(hits
                .into_iter()
                .map(|hit| {
                    let first = hide_checkbox_ref(hit.body.lines().next().unwrap_or(&hit.title));
                    SearchResult {
                        display: first,
                        docid: hit.docid,
                        path: hit.path.to_string_lossy().to_string(),
                        line_start: hit.line_start,
                        line_end: hit.line_end,
                        score: hit.score,
                        body: hit.body,
                    }
                })
                .collect())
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
