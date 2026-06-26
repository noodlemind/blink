use std::fs;

use crate::index::reindex::flush_queue_to_store;
use crate::index::store::Store;
use crate::retrieval::ripgrep;
use crate::retrieval::search::document_to_result;
use crate::storage::paths::Paths;

use super::types::{GetResult, RecallOptions, SearchResult};

pub fn recall(
    paths: &Paths,
    query: &str,
    opts: RecallOptions,
) -> Result<Vec<SearchResult>, Box<dyn std::error::Error>> {
    if opts.no_index {
        return ripgrep::search(paths, query, opts.limit).map(map_results);
    }

    let _ = flush_queue_to_store(paths)?;

    if !paths.index_db().exists() {
        let _ = crate::index::reindex::reindex_notebook(paths)?;
    }

    let store = Store::open(&paths.index_db())?;
    let docs = store.search_fts(query, opts.limit, None, None)?;
    Ok(docs
        .iter()
        .map(|d| map_result(document_to_result(d, opts.explain)))
        .collect())
}

pub fn recent(
    paths: &Paths,
    limit: u32,
    days: u32,
) -> Result<Vec<SearchResult>, Box<dyn std::error::Error>> {
    let _ = flush_queue_to_store(paths)?;
    let store = Store::open(&paths.index_db())?;
    let docs = store.recent(limit, days)?;
    Ok(docs
        .iter()
        .map(|d| map_result(document_to_result(d, false)))
        .collect())
}

pub fn get(
    paths: &Paths,
    docid: &str,
    context: u32,
) -> Result<GetResult, Box<dyn std::error::Error>> {
    let _ = flush_queue_to_store(paths)?;
    let store = Store::open(&paths.index_db())?;
    let id = docid.trim_start_matches('#');
    let doc = store
        .get_by_docid(id)?
        .ok_or_else(|| format!("no entry for #{id}"))?;

    if context == 0 {
        return Ok(GetResult {
            docid: doc.docid,
            body: doc.body,
        });
    }

    let content = fs::read_to_string(&doc.path)?;
    let lines: Vec<&str> = content.lines().collect();
    let start = (doc.line_start as usize).saturating_sub(1);
    let end = (doc.line_end as usize).min(lines.len());
    let ctx_start = start.saturating_sub(context as usize);
    let ctx_end = (end + context as usize).min(lines.len());

    Ok(GetResult {
        docid: doc.docid,
        body: lines[ctx_start..ctx_end].join("\n"),
    })
}

fn map_results(results: Vec<crate::retrieval::search::SearchResult>) -> Vec<SearchResult> {
    results.into_iter().map(map_result).collect()
}

fn map_result(r: crate::retrieval::search::SearchResult) -> SearchResult {
    SearchResult {
        display: r.display,
        docid: r.docid,
        path: r.path,
        line_start: r.line_start,
        line_end: r.line_end,
        score: r.score,
        body: r.body,
    }
}
