use crate::index::store::Document;

pub fn explain_document(doc: &Document) -> String {
    format!(
        "docid=#{} score={:.4} path={} lines={}-{} created={}",
        doc.docid,
        doc.rank.abs(),
        doc.path,
        doc.line_start,
        doc.line_end,
        doc.created_at
    )
}
