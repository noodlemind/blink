use crate::index::reindex::flush_queue_to_store;
use crate::index::store::Store;
use crate::storage::paths::Paths;

use super::ripgrep;
use super::search::{document_to_result, SearchResult};

pub fn search(
    paths: &Paths,
    query: &str,
    limit: u32,
    explain: bool,
    no_index: bool,
) -> Result<Vec<SearchResult>, Box<dyn std::error::Error>> {
    if no_index {
        return ripgrep::search(paths, query, limit);
    }

    let _ = flush_queue_to_store(paths)?;

    if !paths.index_db().exists() {
        let _ = crate::index::reindex::reindex_notebook(paths)?;
    }

    let store = Store::open(&paths.index_db())?;
    let docs = store.search_fts(query, limit, None, None)?;
    Ok(docs
        .iter()
        .map(|d| document_to_result(d, explain))
        .collect())
}
