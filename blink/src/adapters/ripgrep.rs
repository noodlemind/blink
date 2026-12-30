use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Command;

use blink_core::markdown::{is_zettel_content, parse_entries};
use blink_core::{Entry, FindPort, FindQuery};

use crate::adapters::checkbox::hide_checkbox_ref;
use crate::engine::types::SearchResult;

pub fn search(
    notebook: &Path,
    finder: &dyn FindPort,
    query: &str,
    limit: u32,
) -> Result<Vec<SearchResult>, Box<dyn std::error::Error>> {
    if query.trim().is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    // ripgrep matches one literal; word-by-word, quoted and operator queries need the entry
    // matcher.
    if query.split_whitespace().nth(1).is_some() || query.contains('"') {
        return search_with_finder(finder, query, limit);
    }
    let output = Command::new("rg")
        .arg("-F")
        .arg("--smart-case")
        .arg("--line-number")
        .arg("--no-heading")
        .arg("--null")
        .arg("--no-ignore")
        .arg("--glob")
        .arg("*.md")
        .arg("--glob")
        .arg("!trails/**")
        .arg("--glob")
        .arg("!archive/**")
        .arg("--max-count")
        .arg(limit.to_string())
        .arg("--")
        .arg(query)
        .arg(notebook)
        .output();

    match output {
        Ok(out) if out.status.success() || !out.stdout.is_empty() => {
            let text = String::from_utf8_lossy(&out.stdout);
            let mut results = Vec::new();
            let mut entry_cache: HashMap<String, (bool, Vec<Entry>)> = HashMap::new();
            for line in text.lines().take(limit as usize) {
                if let Some(mut result) = parse_rg_line(line) {
                    enrich_rg_result(&mut result, &mut entry_cache);
                    results.push(result);
                }
            }
            Ok(results)
        }
        Ok(out) if out.status.code() == Some(1) => Ok(Vec::new()),
        _ => search_with_finder(finder, query, limit),
    }
}

fn search_with_finder(
    finder: &dyn FindPort,
    query: &str,
    limit: u32,
) -> Result<Vec<SearchResult>, Box<dyn std::error::Error>> {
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

fn enrich_rg_result(result: &mut SearchResult, cache: &mut HashMap<String, (bool, Vec<Entry>)>) {
    if !cache.contains_key(&result.path) {
        let p = Path::new(&result.path);
        let parsed = fs::read_to_string(&result.path)
            .map(|content| (is_zettel_content(&content, p), parse_entries(&content, p)))
            .unwrap_or_default();
        cache.insert(result.path.clone(), parsed);
    }
    if let Some((is_zettel, entries)) = cache.get(&result.path) {
        let matched = entries
            .iter()
            .find(|e| result.line_start >= e.line_start && result.line_start <= e.line_end)
            .or_else(|| {
                if *is_zettel {
                    entries.first().filter(|e| result.line_start < e.line_start)
                } else {
                    None
                }
            });
        if let Some(entry) = matched {
            result.docid = entry.docid.clone();
            result.body = entry.body.clone();
            result.line_end = entry.line_end;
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

    #[test]
    fn search_handles_literal_flags_zero_matches_and_populates_docid() {
        use blink_core::paths::NotebookPaths;
        use blink_core::{CapturePort, CaptureRequest, MarkdownSubstrate};

        let dir = tempfile::tempdir().unwrap();
        let sub = MarkdownSubstrate::new(NotebookPaths::new(dir.path().to_path_buf()));
        let rec = sub
            .capture(&CaptureRequest::raw("- [ ] Check -flag and [[Alpha]]"))
            .unwrap();

        let hits = search(&sub.paths().notebook_dir, &sub, "-flag", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].docid, rec.docid);
        assert!(hits[0].body.contains("[[Alpha]]"));

        let fallback_hits = search_with_finder(&sub, "-flag", 10).unwrap();
        assert_eq!(fallback_hits.len(), 1);
        assert_eq!(fallback_hits[0].docid, rec.docid);
        assert!(fallback_hits[0].body.contains("[[Alpha]]"));

        let empty = search(&sub.paths().notebook_dir, &sub, "no-such-term-xyz", 10).unwrap();
        assert!(empty.is_empty());

        let fallback_empty = search_with_finder(&sub, "no-such-term-xyz", 10).unwrap();
        assert!(fallback_empty.is_empty());
    }
}
