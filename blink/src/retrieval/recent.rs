use crate::index::reindex::flush_queue_to_store;
use crate::index::store::Store;
use crate::retrieval::search::document_to_result;
use crate::storage::paths::Paths;

pub fn recent(
    paths: &Paths,
    limit: u32,
    days: u32,
) -> Result<Vec<super::search::SearchResult>, Box<dyn std::error::Error>> {
    let _ = flush_queue_to_store(paths)?;
    let store = Store::open(&paths.index_db())?;
    let docs = store.recent(limit, days)?;
    Ok(docs
        .iter()
        .map(|d| document_to_result(d, false))
        .collect())
}
