use crate::index::store::Document;
use crate::retrieval::checkbox::hide_checkbox_ref;

#[derive(Debug, Clone)]
pub struct SearchResult {
    pub display: String,
    pub docid: String,
    pub path: String,
    pub line_start: u32,
    pub line_end: u32,
    pub score: f64,
    pub body: String,
}

pub fn document_to_result(doc: &Document, explain: bool) -> SearchResult {
    let first_line = hide_checkbox_ref(doc.body.lines().next().unwrap_or(&doc.title));
    let display = if explain {
        format!(
            "#{} {:.2} {}",
            doc.docid,
            doc.rank.abs(),
            first_line
        )
    } else {
        first_line
    };
    SearchResult {
        display,
        docid: doc.docid.clone(),
        path: doc.path.clone(),
        line_start: doc.line_start,
        line_end: doc.line_end,
        score: doc.rank,
        body: doc.body.clone(),
    }
}
