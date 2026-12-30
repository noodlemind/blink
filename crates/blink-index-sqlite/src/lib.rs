use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use blink_core::frontmatter::{parse_yaml_frontmatter, ParsedFrontmatter};
use blink_core::fs_safe::compute_rev;
use blink_core::markdown::{
    extract_links, file_date, is_zettel_content, normalize_node_key, note_stem_title, parse_blocks,
    parse_entries, unwrap_node_target,
};
use blink_core::{
    CoreError, DerivedIndex, Entry, FindHit, FindPort, FindQuery, FindScope, LinkKind, ReadPort,
    ReadRequest,
};
use rusqlite::types::Value as SqlValue;
use rusqlite::{params, Connection};

pub mod parsers;
pub mod store;
pub mod types;

pub use parsers::{
    file_display_label, find_whole_word_case_insensitive, line_contains_unlinked_term,
};
pub use store::{sanitize_fts_query, SCHEMA_VERSION};
pub use types::*;

pub type DocHitWithMeta = (FindHit, String, Option<String>, String);

use parsers::{
    collect_fenced_lines, collect_immediate_children_str, index_file_meetings_conn,
    index_file_tasks_conn, index_file_urls_conn,
};
use store::{
    delete_file_rows_conn, escape_like_prefix, file_fingerprint, insert_entry_conn,
    is_corruption_error, resolve_edge_destinations_conn, resolve_file_rel_conn, Store,
};

struct IndexState {
    store: Option<Store>,
    last_sync: Option<Instant>,
    sync_ttl: Duration,
}

/// Derived SQLite FTS5 + knowledge-graph index built purely from Markdown files via [`ReadPort`].
///
/// The database at `db_path` is strictly disposable and non-authoritative: deleting or
/// corrupting it triggers a clean rebuild from Markdown.
#[derive(Clone)]
pub struct SqliteIndex {
    db_path: PathBuf,
    state: Arc<Mutex<IndexState>>,
}

impl fmt::Debug for SqliteIndex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SqliteIndex")
            .field("db_path", &self.db_path)
            .finish_non_exhaustive()
    }
}

impl SqliteIndex {
    pub fn new(db_path: PathBuf) -> Self {
        Self {
            db_path,
            state: Arc::new(Mutex::new(IndexState {
                store: None,
                last_sync: None,
                sync_ttl: Duration::ZERO,
            })),
        }
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    pub fn set_sync_ttl(&self, ttl: Duration) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.sync_ttl = ttl;
    }

    pub fn invalidate_sync(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.last_sync = None;
    }

    /// Incrementally synchronize `index.sqlite` with the Markdown files on disk.
    ///
    /// If the index file is missing or corrupt, performs a full [`DerivedIndex::rebuild`].
    pub fn sync(&self, reader: &dyn ReadPort) -> Result<SyncReport, IndexError> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.sync_locked(&mut state, reader, false)
    }

    fn with_synced_store<T>(
        &self,
        reader: &dyn ReadPort,
        f: impl FnOnce(&mut Store) -> Result<T, IndexError>,
    ) -> Result<T, IndexError> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.sync_locked(&mut state, reader, true)?;
        let store = state
            .store
            .as_mut()
            .expect("sync_locked always leaves an open Store");
        f(store)
    }

    fn sync_locked(
        &self,
        state: &mut IndexState,
        reader: &dyn ReadPort,
        respect_ttl: bool,
    ) -> Result<SyncReport, IndexError> {
        if !self.db_path.exists() {
            state.store = None;
            state.last_sync = None;
            self.rebuild_locked(state, reader)?;
            return Ok(SyncReport {
                files_reindexed: 0,
                files_removed: 0,
                rebuilt: true,
            });
        }

        if respect_ttl
            && state.store.is_some()
            && state.sync_ttl > Duration::ZERO
            && state
                .last_sync
                .is_some_and(|t| t.elapsed() < state.sync_ttl)
        {
            return Ok(SyncReport::default());
        }

        if state.store.is_none() {
            match Store::open(&self.db_path) {
                Ok(store) => state.store = Some(store),
                Err(err) if is_corruption_error(&err) => {
                    self.rebuild_locked(state, reader)?;
                    return Ok(SyncReport {
                        files_reindexed: 0,
                        files_removed: 0,
                        rebuilt: true,
                    });
                }
                Err(err) => return Err(err.into()),
            }
        }

        let existing = match state
            .store
            .as_ref()
            .expect("store opened above")
            .indexed_file_meta()
        {
            Ok(map) => map,
            Err(err) if is_corruption_error(&err) => {
                self.rebuild_locked(state, reader)?;
                return Ok(SyncReport {
                    files_reindexed: 0,
                    files_removed: 0,
                    rebuilt: true,
                });
            }
            Err(err) => return Err(err.into()),
        };

        let store = state.store.as_ref().expect("store opened above");
        let disk_files = reader.list_files(None)?;
        let mut disk_map: HashMap<String, (PathBuf, i64, i64, i64)> =
            HashMap::with_capacity(disk_files.len());
        for path in disk_files {
            if let Ok((mtime_ns, ctime_ns, size_bytes)) = file_fingerprint(&path) {
                disk_map.insert(
                    path.to_string_lossy().to_string(),
                    (path, mtime_ns, ctime_ns, size_bytes),
                );
            }
        }

        let mut report = SyncReport::default();
        let tx = store.conn.unchecked_transaction()?;
        let mut affected_keys: HashSet<String> = HashSet::new();

        for old_path in existing.keys() {
            if !disk_map.contains_key(old_path) {
                collect_node_keys_for_path(&tx, old_path, &mut affected_keys)?;
                delete_file_rows_conn(&tx, old_path)?;
                tx.prepare_cached("DELETE FROM indexed_files WHERE path = ?1")?
                    .execute(params![old_path])?;
                report.files_removed += 1;
            }
        }

        for (path_str, (path, mtime_ns, ctime_ns, size_bytes)) in &disk_map {
            let needs_update = existing.get(path_str).is_none_or(|&(old_m, old_c, old_s)| {
                old_m != *mtime_ns || old_c != *ctime_ns || old_s != *size_bytes
            });
            if needs_update {
                collect_node_keys_for_path(&tx, path_str, &mut affected_keys)?;
                index_single_file_conn(&tx, reader, path, *mtime_ns, *ctime_ns, *size_bytes)?;
                report.files_reindexed += 1;
            }
        }

        if report.files_removed > 0 || report.files_reindexed > 0 {
            reconcile_affected_nodes_conn(&tx, reader, &affected_keys)?;
            prune_orphan_virtual_nodes_conn(&tx)?;
            resolve_edge_destinations_conn(&tx)?;
            blink_core::trace::emit(
                "index.sync",
                None,
                &format!(
                    "reindexed={} removed={}",
                    report.files_reindexed, report.files_removed
                ),
            );
        }
        tx.commit()?;

        state.last_sync = Some(Instant::now());
        Ok(report)
    }

    /// Read-only verification comparing `index.sqlite` (`files` table) against disk Markdown
    /// returned by `reader.list_files(None)`. Never modifies or creates the SQLite file.
    pub fn verify_against(
        &self,
        reader: &dyn ReadPort,
    ) -> Result<Vec<(String, String)>, IndexError> {
        let disk_files = reader.list_files(None)?;
        if !self.db_path.exists() {
            return Ok(disk_files
                .into_iter()
                .map(|p| {
                    (
                        p.to_string_lossy().to_string(),
                        "SQLite index missing".into(),
                    )
                })
                .collect());
        }
        let conn = rusqlite::Connection::open_with_flags(
            &self.db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let mut stmt = conn.prepare("SELECT path, rev FROM files")?;
        let mut indexed: HashMap<String, String> = HashMap::new();
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (p, r) = row?;
            indexed.insert(p, r);
        }

        let mut mismatches = Vec::new();
        let mut seen_disk = HashSet::new();
        for file in disk_files {
            let p_str = file.to_string_lossy().to_string();
            seen_disk.insert(p_str.clone());
            match reader.read(&ReadRequest::file(&file)) {
                Ok(read_res) => {
                    let disk_rev = if read_res.rev.is_empty() {
                        compute_rev(read_res.body.as_bytes())
                    } else {
                        read_res.rev
                    };
                    match indexed.get(&p_str) {
                        None => mismatches.push((p_str, "missing from SQLite index".into())),
                        Some(idx_rev) if idx_rev != &disk_rev => {
                            mismatches.push((p_str, "SQLite index rev differs from disk".into()));
                        }
                        Some(_) => {}
                    }
                }
                Err(err) => mismatches.push((p_str, format!("unreadable on disk: {err}"))),
            }
        }
        for idx_path in indexed.keys() {
            if !seen_disk.contains(idx_path) {
                mismatches.push((
                    idx_path.clone(),
                    "stale row in SQLite index (missing on disk)".into(),
                ));
            }
        }
        mismatches.sort();
        Ok(mismatches)
    }

    pub fn resolve_stable_id(
        &self,
        reader: &dyn ReadPort,
        stable_id: &str,
    ) -> Result<Option<PathBuf>, IndexError> {
        let needle = stable_id.trim();
        if needle.is_empty() {
            return Ok(None);
        }
        self.with_synced_store(reader, |store| {
            let mut stmt = store.conn.prepare(
                "SELECT path FROM files WHERE stable_id = ?1 ORDER BY rel_path ASC LIMIT 1",
            )?;
            let mut rows = stmt.query(params![needle])?;
            if let Some(row) = rows.next()? {
                let p: String = row.get(0)?;
                Ok(Some(PathBuf::from(p)))
            } else {
                Ok(None)
            }
        })
    }

    pub fn query_files(
        &self,
        reader: &dyn ReadPort,
        query: Option<&str>,
        filters: &[(String, String)],
        prefix: Option<&str>,
        limit: u32,
    ) -> Result<Vec<IndexedFileHit>, IndexError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        self.with_synced_store(reader, |store| {
            let mut sql = String::new();
            let mut sql_params: Vec<SqlValue> = Vec::new();
            let trimmed_query = query.map(str::trim).filter(|q| !q.is_empty());

            if let Some(q) = trimmed_query {
                let fts = sanitize_fts_query(q);
                sql.push_str(
                    "SELECT f.path, f.rel_path, f.stable_id, f.rev, f.title, f.fm_json,
                            -bm25(files_fts, 10.0, 1.0, 4.0) AS score
                     FROM files_fts
                     JOIN files f ON f.rowid = files_fts.rowid
                     WHERE files_fts MATCH ?",
                );
                sql_params.push(SqlValue::Text(fts));
            } else {
                sql.push_str(
                    "SELECT f.path, f.rel_path, f.stable_id, f.rev, f.title, f.fm_json,
                            0.0 AS score
                     FROM files f
                     WHERE 1 = 1",
                );
            }

            if let Some(raw_prefix) = prefix.map(str::trim).filter(|p| !p.is_empty()) {
                let norm = raw_prefix.replace('\\', "/");
                let had_trailing_slash = norm.ends_with('/');
                let clean = norm.trim_matches('/');
                if !clean.is_empty() {
                    let escaped = escape_like_prefix(clean);
                    if had_trailing_slash {
                        sql.push_str(" AND f.rel_path LIKE ? ESCAPE '\\'");
                        sql_params.push(SqlValue::Text(format!("{escaped}/%")));
                    } else {
                        sql.push_str(" AND (f.rel_path = ? OR f.rel_path LIKE ? ESCAPE '\\')");
                        sql_params.push(SqlValue::Text(clean.to_string()));
                        sql_params.push(SqlValue::Text(format!("{escaped}/%")));
                    }
                }
            }

            for (raw_k, raw_v) in filters {
                let key = raw_k.trim();
                let val = raw_v.trim();
                if key.is_empty() {
                    continue;
                }
                sql.push_str(
                    " AND EXISTS (
                        SELECT 1 FROM fm_scalar fs
                        WHERE fs.path = f.rel_path
                          AND LOWER(fs.key) = LOWER(?)
                          AND (fs.value = ? OR (fs.value_type IN ('text','bool') AND LOWER(fs.value) = LOWER(?)))
                    )",
                );
                sql_params.push(SqlValue::Text(key.to_string()));
                sql_params.push(SqlValue::Text(val.to_string()));
                sql_params.push(SqlValue::Text(val.to_string()));
            }

            if let Some(q) = trimmed_query {
                sql.push_str(" ORDER BY ");
                if let Some(phrase) = store::side_by_side_query(q) {
                    sql.push_str(
                        "f.rowid IN (SELECT rowid FROM files_fts WHERE files_fts MATCH ?) DESC, ",
                    );
                    sql_params.push(SqlValue::Text(phrase));
                }
                sql.push_str(
                    "bm25(files_fts, 10.0, 1.0, 4.0) ASC, f.mtime_ns DESC, f.rel_path ASC LIMIT ?",
                );
            } else {
                sql.push_str(" ORDER BY f.mtime_ns DESC, f.rel_path ASC LIMIT ?");
            }
            sql_params.push(SqlValue::Integer(limit as i64));

            let mut stmt = store.conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(sql_params.iter()), |row| {
                Ok(IndexedFileHit {
                    path: PathBuf::from(row.get::<_, String>(0)?),
                    rel_path: row.get(1)?,
                    stable_id: row.get(2)?,
                    rev: row.get(3)?,
                    title: row.get(4)?,
                    fm_json: row.get(5)?,
                    score: row.get(6)?,
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    pub fn file_edges(
        &self,
        reader: &dyn ReadPort,
        target_rel_or_id: &str,
        depth: u32,
    ) -> Result<Vec<IndexedEdge>, IndexError> {
        self.file_edges_filtered(reader, target_rel_or_id, depth, EdgeDirection::Both, &[])
    }

    pub fn file_edges_filtered(
        &self,
        reader: &dyn ReadPort,
        target_rel_or_id: &str,
        depth: u32,
        direction: EdgeDirection,
        kinds: &[String],
    ) -> Result<Vec<IndexedEdge>, IndexError> {
        let trimmed = target_rel_or_id.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let max_depth = depth.clamp(1, 5);
        self.with_synced_store(reader, |store| {
            let mut frontier: Vec<String> = Vec::new();
            let mut seen_nodes: HashSet<String> = HashSet::new();
            let mut seen_edges: HashSet<(String, u32, String, String)> = HashSet::new();
            let mut out = Vec::new();

            if let Some(rel) = resolve_file_rel_conn(&store.conn, trimmed)? {
                if seen_nodes.insert(rel.clone()) {
                    frontier.push(rel.clone());
                }
                let mut fstmt = store
                    .conn
                    .prepare("SELECT stable_id, title FROM files WHERE rel_path = ?1 LIMIT 1")?;
                if let Ok((sid, title)) = fstmt.query_row(params![rel], |row| {
                    Ok((row.get::<_, Option<String>>(0)?, row.get::<_, String>(1)?))
                }) {
                    if let Some(id) = sid {
                        if seen_nodes.insert(id.clone()) {
                            frontier.push(id.clone());
                        }
                        let norm_id = normalize_node_key(&id);
                        if !norm_id.is_empty() && seen_nodes.insert(norm_id.clone()) {
                            frontier.push(norm_id);
                        }
                    }
                    let norm_title = normalize_node_key(&title);
                    if !norm_title.is_empty() && seen_nodes.insert(norm_title.clone()) {
                        frontier.push(norm_title);
                    }
                }
            }
            if seen_nodes.insert(trimmed.to_string()) {
                frontier.push(trimmed.to_string());
            }
            let norm = normalize_node_key(unwrap_node_target(trimmed));
            if !norm.is_empty() && seen_nodes.insert(norm.clone()) {
                frontier.push(norm);
            }

            let sql = match direction {
                EdgeDirection::Out => {
                    "SELECT src_path, src_line, kind, dst, dst_path
                     FROM edges
                     WHERE src_path = ?1
                     ORDER BY src_path ASC, src_line ASC, kind ASC, dst ASC"
                }
                EdgeDirection::In => {
                    "SELECT src_path, src_line, kind, dst, dst_path
                     FROM edges
                     WHERE dst_path = ?1 OR (dst_path IS NULL AND dst = ?1)
                     ORDER BY src_path ASC, src_line ASC, kind ASC, dst ASC"
                }
                EdgeDirection::Both => {
                    "SELECT src_path, src_line, kind, dst, dst_path
                     FROM edges
                     WHERE src_path = ?1 OR dst_path = ?1 OR dst = ?1
                     ORDER BY src_path ASC, src_line ASC, kind ASC, dst ASC"
                }
            };

            let mut stmt = store.conn.prepare(sql)?;
            for _ in 0..max_depth {
                if frontier.is_empty() {
                    break;
                }
                let mut next_frontier = Vec::new();
                for node in &frontier {
                    let rows = stmt.query_map(params![node], |row| {
                        Ok(IndexedEdge {
                            src_path: row.get(0)?,
                            src_line: row.get::<_, i64>(1)?.max(0) as u32,
                            kind: row.get(2)?,
                            dst: row.get(3)?,
                            dst_path: row.get(4)?,
                        })
                    })?;
                    for edge_res in rows {
                        let edge = edge_res?;
                        if !edge_kind_matches(&edge.kind, kinds) {
                            continue;
                        }
                        let key = (
                            edge.src_path.clone(),
                            edge.src_line,
                            edge.kind.clone(),
                            edge.dst.clone(),
                        );
                        if seen_edges.insert(key) {
                            match direction {
                                EdgeDirection::Out => {
                                    if let Some(ref dp) = edge.dst_path {
                                        if seen_nodes.insert(dp.clone()) {
                                            next_frontier.push(dp.clone());
                                        }
                                    } else if seen_nodes.insert(edge.dst.clone()) {
                                        next_frontier.push(edge.dst.clone());
                                    }
                                }
                                EdgeDirection::In => {
                                    if seen_nodes.insert(edge.src_path.clone()) {
                                        next_frontier.push(edge.src_path.clone());
                                    }
                                }
                                EdgeDirection::Both => {
                                    if seen_nodes.insert(edge.src_path.clone()) {
                                        next_frontier.push(edge.src_path.clone());
                                    }
                                    if let Some(ref dp) = edge.dst_path {
                                        if seen_nodes.insert(dp.clone()) {
                                            next_frontier.push(dp.clone());
                                        }
                                    } else if seen_nodes.insert(edge.dst.clone()) {
                                        next_frontier.push(edge.dst.clone());
                                    }
                                }
                            }
                            out.push(edge);
                        }
                    }
                }
                frontier = next_frontier;
            }

            out.sort_by(|a, b| {
                a.src_path
                    .cmp(&b.src_path)
                    .then_with(|| a.src_line.cmp(&b.src_line))
                    .then_with(|| a.kind.cmp(&b.kind))
                    .then_with(|| a.dst.cmp(&b.dst))
            });
            Ok(out)
        })
    }

    pub fn load_graph_snapshot(
        &self,
        reader: &dyn ReadPort,
    ) -> Result<IndexedGraphSnapshot, IndexError> {
        self.with_synced_store(reader, |store| {
            let mut nodes = Vec::new();
            {
                let mut stmt = store.conn.prepare(
                    "SELECT rel_path, stable_id, title, fm_json FROM files ORDER BY rel_path ASC",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok(IndexedGraphNode {
                        rel_path: row.get(0)?,
                        stable_id: row.get(1)?,
                        title: row.get(2)?,
                        fm_json: row.get(3)?,
                    })
                })?;
                for r in rows {
                    nodes.push(r?);
                }
            }

            let mut edges = Vec::new();
            {
                let mut stmt = store.conn.prepare(
                    "SELECT src_path, src_line, kind, dst, dst_path
                     FROM edges
                     ORDER BY src_path ASC, src_line ASC, kind ASC, dst ASC",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok(IndexedEdge {
                        src_path: row.get(0)?,
                        src_line: row.get::<_, i64>(1)?.max(0) as u32,
                        kind: row.get(2)?,
                        dst: row.get(3)?,
                        dst_path: row.get(4)?,
                    })
                })?;
                for r in rows {
                    edges.push(r?);
                }
            }

            let mut aliases = Vec::new();
            {
                let mut stmt = store.conn.prepare(
                    "SELECT path, value FROM fm_scalar
                     WHERE LOWER(key) = 'aliases'
                     ORDER BY path ASC, ord ASC",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?;
                for r in rows {
                    let (rel_path, alias) = r?;
                    let norm = normalize_node_key(&alias);
                    if !norm.is_empty() {
                        aliases.push((norm, rel_path));
                    }
                }
            }

            Ok(IndexedGraphSnapshot {
                nodes,
                edges,
                aliases,
            })
        })
    }

    pub fn superseded_by(
        &self,
        reader: &dyn ReadPort,
        target_rel_or_id: &str,
    ) -> Result<Vec<String>, IndexError> {
        let trimmed = target_rel_or_id.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        self.with_synced_store(reader, |store| {
            let mut candidates = vec![trimmed.to_string()];
            let norm_arg = normalize_node_key(unwrap_node_target(trimmed));
            if !norm_arg.is_empty() && !candidates.contains(&norm_arg) {
                candidates.push(norm_arg);
            }
            if let Some(rel) = resolve_file_rel_conn(&store.conn, trimmed)? {
                if !candidates.contains(&rel) {
                    candidates.push(rel.clone());
                }
                let mut stmt = store
                    .conn
                    .prepare("SELECT stable_id, title FROM files WHERE rel_path = ?1 LIMIT 1")?;
                if let Ok((sid, title)) = stmt.query_row(params![rel], |row| {
                    Ok((row.get::<_, Option<String>>(0)?, row.get::<_, String>(1)?))
                }) {
                    if let Some(id) = sid {
                        if !candidates.contains(&id) {
                            candidates.push(id.clone());
                        }
                        let norm_id = normalize_node_key(&id);
                        if !norm_id.is_empty() && !candidates.contains(&norm_id) {
                            candidates.push(norm_id);
                        }
                    }
                    let norm_t = normalize_node_key(&title);
                    if !norm_t.is_empty() && !candidates.contains(&norm_t) {
                        candidates.push(norm_t);
                    }
                }
            }

            let mut out = Vec::new();
            let mut seen = HashSet::new();
            let mut stmt = store.conn.prepare(
                "SELECT src_path FROM edges
                 WHERE kind = 'fm:supersedes' AND (dst = ?1 OR dst_path = ?1)
                 ORDER BY src_path ASC",
            )?;
            for cand in &candidates {
                let rows = stmt.query_map(params![cand], |row| row.get::<_, String>(0))?;
                for r in rows {
                    let s = r?;
                    if seen.insert(s.clone()) {
                        out.push(s);
                    }
                }
            }
            Ok(out)
        })
    }

    pub fn search(
        &self,
        reader: &dyn ReadPort,
        query: &str,
        limit: u32,
    ) -> Result<Vec<FindHit>, IndexError> {
        if limit == 0 || query.trim().is_empty() {
            return Ok(Vec::new());
        }
        self.with_synced_store(reader, |store| {
            Ok(store.search_fts(query, limit, None, None)?)
        })
    }

    pub fn recent(
        &self,
        reader: &dyn ReadPort,
        limit: u32,
        days: u32,
    ) -> Result<Vec<FindHit>, IndexError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        self.with_synced_store(reader, |store| Ok(store.recent(limit, days)?))
    }

    pub fn get_by_docid(
        &self,
        reader: &dyn ReadPort,
        docid: &str,
    ) -> Result<Option<FindHit>, IndexError> {
        self.with_synced_store(reader, |store| Ok(store.get_by_docid(docid)?))
    }

    pub fn get_by_docid_with_meta(
        &self,
        reader: &dyn ReadPort,
        docid: &str,
    ) -> Result<Option<DocHitWithMeta>, IndexError> {
        self.with_synced_store(reader, |store| {
            let Some(hit) = store.get_by_docid(docid)? else {
                return Ok(None);
            };
            let Some((rel_path, stable_id, rev)) = store.get_file_meta_by_path(&hit.path)? else {
                return Ok(None);
            };
            Ok(Some((hit, rel_path, stable_id, rev)))
        })
    }

    pub fn list_nodes(
        &self,
        reader: &dyn ReadPort,
        query: &str,
        limit: u32,
    ) -> Result<Vec<NodeSummary>, IndexError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        self.with_synced_store(reader, |store| Ok(store.list_nodes(query, limit)?))
    }

    pub fn resolve_node(
        &self,
        reader: &dyn ReadPort,
        target: &str,
    ) -> Result<Option<NodeSummary>, IndexError> {
        self.with_synced_store(reader, |store| Ok(store.resolve_node(target)?))
    }

    pub fn linked_references(
        &self,
        reader: &dyn ReadPort,
        title: &str,
        aliases: &[String],
    ) -> Result<Vec<BacklinkHit>, IndexError> {
        self.with_synced_store(reader, |store| {
            linked_references_with_store(store, title, aliases)
        })
    }

    pub fn unlinked_references(
        &self,
        reader: &dyn ReadPort,
        title: &str,
        aliases: &[String],
        exclude_path: Option<&Path>,
        limit: u32,
    ) -> Result<Vec<UnlinkedHit>, IndexError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        self.with_synced_store(reader, |store| {
            unlinked_references_with_store(store, title, aliases, exclude_path, limit)
        })
    }

    pub fn open_node_bundle(
        &self,
        reader: &dyn ReadPort,
        target: &str,
        unlinked_limit: u32,
    ) -> Result<NodeBundle, IndexError> {
        self.with_synced_store(reader, |store| {
            let clean = unwrap_node_target(target);
            let node_opt = store.resolve_node(clean)?;
            let (title, aliases, exclude_path) = match &node_opt {
                Some(node) => (
                    node.title.as_str(),
                    node.aliases.as_slice(),
                    node.path.as_deref(),
                ),
                None => (clean, &[][..], None),
            };
            let linked = if node_opt.is_some() {
                linked_references_with_store(store, title, aliases)?
            } else {
                Vec::new()
            };
            let unlinked = unlinked_references_with_store(
                store,
                title,
                aliases,
                exclude_path,
                unlinked_limit,
            )?;
            Ok((node_opt, linked, unlinked))
        })
    }

    /// Words used in the notes, for spelling suggestions.
    pub fn vocabulary(&self, reader: &dyn ReadPort) -> Result<Vec<(String, u64)>, IndexError> {
        self.with_synced_store(reader, |store| Ok(store.vocabulary()?))
    }

    pub fn recall_linked_for_query(
        &self,
        reader: &dyn ReadPort,
        node_key: &str,
        limit: u32,
    ) -> Result<Vec<BacklinkHit>, IndexError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        self.with_synced_store(reader, |store| {
            let mut hits = if let Some(node) = store.resolve_node(node_key)? {
                linked_references_with_store(store, &node.title, &node.aliases)?
            } else {
                let matching = store.list_nodes(node_key, 10)?;
                if matching.is_empty() {
                    linked_references_with_store(store, node_key, &[])?
                } else {
                    let mut collected = Vec::new();
                    let mut seen = HashSet::new();
                    for node in matching {
                        for hit in linked_references_with_store(store, &node.title, &node.aliases)?
                        {
                            if seen.insert((hit.source_path.clone(), hit.source_line)) {
                                collected.push(hit);
                            }
                        }
                    }
                    collected
                }
            };
            hits.truncate(limit as usize);
            Ok(hits)
        })
    }

    pub fn list_tasks(
        &self,
        reader: &dyn ReadPort,
        include_done: bool,
        days: Option<u32>,
    ) -> Result<Vec<IndexedTask>, IndexError> {
        self.with_synced_store(reader, |store| Ok(store.list_tasks(include_done, days)?))
    }

    pub fn list_meetings(&self, reader: &dyn ReadPort) -> Result<Vec<IndexedMeeting>, IndexError> {
        self.with_synced_store(reader, |store| Ok(store.list_meetings()?))
    }

    pub fn list_urls(
        &self,
        reader: &dyn ReadPort,
        query: &str,
        limit: u32,
    ) -> Result<Vec<IndexedUrl>, IndexError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        self.with_synced_store(reader, |store| Ok(store.list_urls(query, limit)?))
    }

    pub fn remove_db_files(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.store = None;
        state.last_sync = None;
        self.remove_db_files_inner();
    }

    fn remove_db_files_inner(&self) {
        let _ = fs::remove_file(&self.db_path);
        let wal = PathBuf::from(format!("{}-wal", self.db_path.display()));
        let shm = PathBuf::from(format!("{}-shm", self.db_path.display()));
        let _ = fs::remove_file(wal);
        let _ = fs::remove_file(shm);
    }

    fn rebuild_locked(
        &self,
        state: &mut IndexState,
        reader: &dyn ReadPort,
    ) -> Result<u32, IndexError> {
        let start = Instant::now();
        state.store = None;
        state.last_sync = None;
        self.remove_db_files_inner();

        let mut store = Store::open(&self.db_path)?;
        let files = reader.list_files(None)?;

        store.conn.pragma_update(None, "user_version", 0)?;
        store.disable_triggers()?;
        let tx = store.conn.transaction()?;
        tx.execute("DELETE FROM documents", [])?;
        tx.execute("DELETE FROM files", [])?;
        tx.execute("DELETE FROM fm_scalar", [])?;
        tx.execute("DELETE FROM edges", [])?;
        tx.execute("DELETE FROM indexed_files", [])?;
        tx.execute("DELETE FROM nodes", [])?;
        tx.execute("DELETE FROM links", [])?;
        tx.execute("DELETE FROM tasks", [])?;
        tx.execute("DELETE FROM meetings", [])?;
        tx.execute("DELETE FROM urls", [])?;

        let mut total = 0u32;
        for file in files {
            let read_res = reader.read(&ReadRequest::file(&file))?;
            let content = read_res.body;
            let rel_path = read_res.rel_path;
            let rev = if read_res.rev.is_empty() {
                compute_rev(content.as_bytes())
            } else {
                read_res.rev
            };
            let parsed_fm = parse_yaml_frontmatter(&content);
            let entries = parse_entries(&content, &file);
            let path_str = file.to_string_lossy().to_string();
            let (mtime_ns, ctime_ns, size_bytes) = file_fingerprint(&file)?;

            for entry in &entries {
                insert_entry_conn(&tx, entry)?;
                total += 1;
            }

            index_file_graph_conn(
                &tx,
                FileGraphInput {
                    path: &file,
                    path_str: &path_str,
                    rel_path: &rel_path,
                    rev: &rev,
                    content: &content,
                    entries: &entries,
                    parsed_fm: &parsed_fm,
                    mtime_ns,
                    size_bytes,
                },
            )?;

            tx.prepare_cached(
                "INSERT OR REPLACE INTO indexed_files (path, mtime_ns, ctime_ns, size_bytes)
                 VALUES (?1, ?2, ?3, ?4)",
            )?
            .execute(params![path_str, mtime_ns, ctime_ns, size_bytes])?;
        }

        resolve_edge_destinations_conn(&tx)?;
        tx.commit()?;
        store.enable_triggers()?;
        store.rebuild_fts()?;
        store
            .conn
            .pragma_update(None, "user_version", SCHEMA_VERSION)?;
        state.store = Some(store);
        state.last_sync = Some(Instant::now());
        blink_core::trace::emit(
            "index.rebuild",
            Some(start.elapsed().as_secs_f64() * 1000.0),
            &format!("entries={total}"),
        );
        Ok(total)
    }
}

impl DerivedIndex for SqliteIndex {
    type Error = IndexError;

    fn rebuild(&self, reader: &dyn ReadPort) -> Result<u32, Self::Error> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.rebuild_locked(&mut state, reader)
    }

    fn refresh_file(&self, reader: &dyn ReadPort, path: &Path) -> Result<u32, Self::Error> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !self.db_path.exists() {
            return self.rebuild_locked(&mut state, reader);
        }
        if state.store.is_none() {
            match Store::open(&self.db_path) {
                Ok(store) => state.store = Some(store),
                Err(err) if is_corruption_error(&err) => {
                    return self.rebuild_locked(&mut state, reader);
                }
                Err(err) => return Err(err.into()),
            }
        }
        let store = state.store.as_ref().expect("store opened above");

        let path_str = path.to_string_lossy().to_string();
        if !path.exists() {
            let tx = store.conn.unchecked_transaction()?;
            let mut affected_keys = HashSet::new();
            collect_node_keys_for_path(&tx, &path_str, &mut affected_keys)?;
            delete_file_rows_conn(&tx, &path_str)?;
            tx.execute(
                "DELETE FROM indexed_files WHERE path = ?1",
                params![path_str],
            )?;
            reconcile_affected_nodes_conn(&tx, reader, &affected_keys)?;
            prune_orphan_virtual_nodes_conn(&tx)?;
            resolve_edge_destinations_conn(&tx)?;
            tx.commit()?;
            return Ok(0);
        }

        let (mtime_ns, ctime_ns, size_bytes) = file_fingerprint(path)?;
        let tx = store.conn.unchecked_transaction()?;
        let mut affected_keys = HashSet::new();
        collect_node_keys_for_path(&tx, &path_str, &mut affected_keys)?;
        let n = index_single_file_conn(&tx, reader, path, mtime_ns, ctime_ns, size_bytes)?;
        reconcile_affected_nodes_conn(&tx, reader, &affected_keys)?;
        prune_orphan_virtual_nodes_conn(&tx)?;
        resolve_edge_destinations_conn(&tx)?;
        tx.commit()?;
        Ok(n)
    }

    fn is_available(&self) -> bool {
        self.db_path.exists()
    }

    fn entry_count(&self) -> Result<u32, Self::Error> {
        if !self.db_path.exists() {
            return Ok(0);
        }
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.store.is_none() {
            state.store = Some(Store::open(&self.db_path)?);
        }
        Ok(state.store.as_ref().expect("store opened above").count()?)
    }
}

fn linked_references_with_store(
    store: &Store,
    title: &str,
    aliases: &[String],
) -> Result<Vec<BacklinkHit>, IndexError> {
    store.linked_references(title, aliases).map_err(Into::into)
}

fn is_eligible_unlinked_term(raw: &str) -> bool {
    let t = raw.trim();
    let count = t.chars().count();
    count >= 3 || (count == 2 && t.chars().all(|c| c.is_ascii_uppercase()))
}

fn unlinked_references_with_store(
    store: &Store,
    title: &str,
    aliases: &[String],
    exclude_path: Option<&Path>,
    limit: u32,
) -> Result<Vec<UnlinkedHit>, IndexError> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let mut terms: Vec<String> = Vec::new();
    if is_eligible_unlinked_term(title) {
        terms.push(title.trim().to_string());
    }
    for alias in aliases {
        if is_eligible_unlinked_term(alias) {
            terms.push(alias.trim().to_string());
        }
    }
    if terms.is_empty() {
        return Ok(Vec::new());
    }

    let mut seen_lines: HashSet<(PathBuf, u32)> = HashSet::new();
    let mut hits = Vec::new();
    let exclude_str = exclude_path.map(|p| p.to_string_lossy().to_string());

    for term in terms {
        let candidates = store.search_fts(&term, (limit * 4).max(20), None, None)?;
        for doc in candidates {
            if exclude_str
                .as_ref()
                .is_some_and(|ex| ex == &doc.path.to_string_lossy())
            {
                continue;
            }
            let mut in_fence = false;
            for (idx, line) in doc.body.lines().enumerate() {
                if line.trim_start().starts_with("```") {
                    in_fence = !in_fence;
                    continue;
                }
                if in_fence {
                    continue;
                }
                let line_no = doc.line_start + idx as u32;
                let line_key = (doc.path.clone(), line_no);
                if seen_lines.contains(&line_key) {
                    continue;
                }
                if line_contains_unlinked_term(line, &term, title, aliases) {
                    seen_lines.insert(line_key);
                    hits.push(UnlinkedHit {
                        docid: doc.docid.clone(),
                        path: doc.path.clone(),
                        source_label: file_display_label(&doc.path),
                        line: line_no,
                        line_text: line.trim().to_string(),
                        matched_term: term.clone(),
                    });
                    if hits.len() >= limit as usize {
                        return Ok(hits);
                    }
                }
            }
        }
    }

    Ok(hits)
}

/// Polymorphic [`FindPort`] adapter backed by [`SqliteIndex`].
pub struct SqliteFindAdapter<'a> {
    index: &'a SqliteIndex,
    reader: &'a dyn ReadPort,
}

impl<'a> SqliteFindAdapter<'a> {
    pub fn new(index: &'a SqliteIndex, reader: &'a dyn ReadPort) -> Self {
        Self { index, reader }
    }
}

impl FindPort for SqliteFindAdapter<'_> {
    fn find(&self, query: &FindQuery) -> Result<Vec<FindHit>, CoreError> {
        let res = match &query.scope {
            FindScope::Text(q) => self.index.search(self.reader, q, query.limit),
            FindScope::Recent { days } => self.index.recent(self.reader, query.limit, *days),
        };
        res.map_err(|err| CoreError::Io(std::io::Error::other(err.to_string())))
    }
}

struct FileGraphInput<'a> {
    path: &'a Path,
    path_str: &'a str,
    rel_path: &'a str,
    rev: &'a str,
    content: &'a str,
    entries: &'a [Entry],
    parsed_fm: &'a ParsedFrontmatter,
    mtime_ns: i64,
    size_bytes: i64,
}

fn collect_node_keys_for_path(
    conn: &Connection,
    path: &str,
    out: &mut HashSet<String>,
) -> rusqlite::Result<()> {
    let mut stmt = conn.prepare_cached("SELECT norm_key FROM nodes WHERE path = ?1")?;
    let rows = stmt.query_map(params![path], |row| row.get::<_, String>(0))?;
    for r in rows {
        out.insert(r?);
    }
    Ok(())
}

fn prune_orphan_virtual_nodes_conn(conn: &Connection) -> rusqlite::Result<()> {
    conn.prepare_cached(
        "DELETE FROM nodes
         WHERE kind = 'virtual'
           AND NOT EXISTS (
               SELECT 1 FROM links WHERE links.target_norm = nodes.norm_key
           )",
    )?
    .execute([])?;
    Ok(())
}

fn reconcile_affected_nodes_conn(
    conn: &Connection,
    reader: &dyn ReadPort,
    affected_keys: &HashSet<String>,
) -> Result<(), IndexError> {
    if affected_keys.is_empty() {
        return Ok(());
    }
    let mut missing_keys = Vec::new();
    {
        let mut check_stmt = conn.prepare_cached(
            "SELECT 1 FROM nodes WHERE norm_key = ?1 AND kind != 'virtual' LIMIT 1",
        )?;
        for key in affected_keys {
            let exists: bool = check_stmt.query_row(params![key], |_| Ok(())).is_ok();
            if !exists {
                missing_keys.push(key.clone());
            }
        }
    }
    if missing_keys.is_empty() {
        return Ok(());
    }

    let missing_set: HashSet<String> = missing_keys.iter().cloned().collect();
    let mut restored_keys: HashSet<String> = HashSet::new();
    let mut candidate_files: Vec<(String, String)> = Vec::new();
    {
        let mut stmt =
            conn.prepare_cached("SELECT path, title FROM files ORDER BY rel_path ASC")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (p, t) = row?;
            let nk = normalize_node_key(&t);
            if missing_set.contains(&nk) {
                candidate_files.push((p, nk));
            }
        }
    }

    for (path_str, nk) in candidate_files {
        if restored_keys.contains(&nk) {
            continue;
        }
        let path = PathBuf::from(&path_str);
        let Ok(read_res) = reader.read(&ReadRequest::file(&path)) else {
            continue;
        };
        if is_zettel_content(&read_res.body, &path) {
            let fm = parse_yaml_frontmatter(&read_res.body);
            let title = fm.title().unwrap_or_else(|| {
                read_res
                    .body
                    .lines()
                    .skip(fm.body_start_line)
                    .find_map(|l| l.trim().strip_prefix("# ").map(|t| t.trim().to_string()))
                    .unwrap_or_else(|| note_stem_title(&path))
            });
            let aliases_joined = fm.aliases().join("\n");
            conn.prepare_cached(
                "INSERT OR REPLACE INTO nodes (norm_key, zettel_id, title, kind, path, aliases)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?
            .execute(params![
                nk,
                fm.id(),
                title,
                NodeKind::Zettel.as_str(),
                path_str,
                aliases_joined,
            ])?;
            restored_keys.insert(nk);
        } else if let Some(date) = file_date(&path) {
            let title = date.format("%Y-%m-%d").to_string();
            conn.prepare_cached(
                "INSERT OR REPLACE INTO nodes (norm_key, zettel_id, title, kind, path, aliases)
                 VALUES (?1, NULL, ?2, ?3, ?4, '')",
            )?
            .execute(params![nk, title, NodeKind::Daily.as_str(), path_str])?;
            restored_keys.insert(nk);
        }
    }

    let mut link_stmt =
        conn.prepare_cached("SELECT target_raw FROM links WHERE target_norm = ?1 LIMIT 1")?;
    let mut virt_stmt = conn.prepare_cached(
        "INSERT OR IGNORE INTO nodes (norm_key, zettel_id, title, kind, path, aliases)
         VALUES (?1, NULL, ?2, ?3, NULL, '')",
    )?;
    for key in missing_keys {
        if restored_keys.contains(&key) {
            continue;
        }
        if let Ok(target_raw) = link_stmt.query_row(params![key], |row| row.get::<_, String>(0)) {
            virt_stmt.execute(params![key, target_raw, NodeKind::Virtual.as_str()])?;
        }
    }

    Ok(())
}

fn index_single_file_conn(
    conn: &Connection,
    reader: &dyn ReadPort,
    path: &Path,
    mtime_ns: i64,
    ctime_ns: i64,
    size_bytes: i64,
) -> Result<u32, IndexError> {
    let path_str = path.to_string_lossy().to_string();
    let read_res = reader.read(&ReadRequest::file(path))?;
    let content = read_res.body;
    let rel_path = read_res.rel_path;
    let rev = if read_res.rev.is_empty() {
        compute_rev(content.as_bytes())
    } else {
        read_res.rev
    };
    let parsed_fm = parse_yaml_frontmatter(&content);
    let entries = parse_entries(&content, path);

    delete_file_rows_conn(conn, &path_str)?;
    let mut total = 0u32;
    for entry in &entries {
        insert_entry_conn(conn, entry)?;
        total += 1;
    }
    index_file_graph_conn(
        conn,
        FileGraphInput {
            path,
            path_str: &path_str,
            rel_path: &rel_path,
            rev: &rev,
            content: &content,
            entries: &entries,
            parsed_fm: &parsed_fm,
            mtime_ns,
            size_bytes,
        },
    )?;
    conn.prepare_cached(
        "INSERT OR REPLACE INTO indexed_files (path, mtime_ns, ctime_ns, size_bytes)
         VALUES (?1, ?2, ?3, ?4)",
    )?
    .execute(params![path_str, mtime_ns, ctime_ns, size_bytes])?;
    Ok(total)
}

fn index_file_graph_conn(conn: &Connection, input: FileGraphInput<'_>) -> rusqlite::Result<()> {
    let FileGraphInput {
        path,
        path_str,
        rel_path,
        rev,
        content,
        entries,
        parsed_fm,
        mtime_ns,
        size_bytes,
    } = input;
    let is_zettel = is_zettel_content(content, path);
    let fm_body_start = if is_zettel {
        parsed_fm.body_start_line
    } else {
        0
    };

    let file_title = parsed_fm.title().unwrap_or_else(|| {
        if let Some(date) = file_date(path) {
            date.format("%Y-%m-%d").to_string()
        } else {
            content
                .lines()
                .skip(parsed_fm.body_start_line)
                .find_map(|l| l.trim().strip_prefix("# ").map(|t| t.trim().to_string()))
                .unwrap_or_else(|| note_stem_title(path))
        }
    });
    let file_body = blink_core::frontmatter::split_frontmatter_span(content)
        .map(|(_, offset, _)| &content[offset..])
        .unwrap_or(content);
    let fm_text = parsed_fm.to_fts_text();
    let fm_json = parsed_fm.to_json_string();
    let stable_id = parsed_fm.id();

    conn.prepare_cached(
        "INSERT OR REPLACE INTO files (path, rel_path, stable_id, rev, title, body, fm_text, fm_json, mtime_ns, size_bytes)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )?
    .execute(params![
        path_str,
        rel_path,
        stable_id,
        rev,
        file_title,
        file_body,
        fm_text,
        fm_json,
        mtime_ns,
        size_bytes,
    ])?;

    {
        let mut fm_stmt = conn.prepare_cached(
            "INSERT OR REPLACE INTO fm_scalar (path, key, value, value_type, ord)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        let mut edge_stmt = conn.prepare_cached(
            "INSERT OR IGNORE INTO edges (src_path, src_line, kind, dst, dst_path)
             VALUES (?1, 0, ?2, ?3, NULL)",
        )?;
        for (key, val) in &parsed_fm.entries {
            let scalars = val.scalar_strings();
            for (ord, (scalar_val, val_type)) in scalars.iter().enumerate() {
                fm_stmt.execute(params![rel_path, key, scalar_val, val_type, ord as i64])?;

                let key_lower = key.to_ascii_lowercase();
                let trimmed_val = scalar_val.trim();
                let extracted = extract_links(trimmed_val);
                let mut emitted_wikilink = false;
                for link in extracted {
                    let target_norm = normalize_node_key(&link.target);
                    if target_norm.is_empty() {
                        continue;
                    }
                    emitted_wikilink = true;
                    edge_stmt.execute(params![rel_path, format!("fm:{key_lower}"), target_norm])?;
                }
                if key_lower == "tags" {
                    let tag_norm = normalize_node_key(trimmed_val.trim_start_matches('#'));
                    if !tag_norm.is_empty() {
                        edge_stmt.execute(params![rel_path, "tag", tag_norm])?;
                    }
                } else if !emitted_wikilink
                    && !trimmed_val.is_empty()
                    && ((trimmed_val.ends_with(".md")
                        && !trimmed_val.contains(char::is_whitespace))
                        || matches!(
                            key_lower.as_str(),
                            "supersedes" | "superseded_by" | "parent" | "related"
                        ))
                {
                    let dst = if trimmed_val.ends_with(".md")
                        && !trimmed_val.contains(char::is_whitespace)
                    {
                        trimmed_val.to_string()
                    } else {
                        normalize_node_key(unwrap_node_target(trimmed_val))
                    };
                    if !dst.is_empty() {
                        edge_stmt.execute(params![rel_path, format!("fm:{key_lower}"), dst])?;
                    }
                }
            }
        }
    }

    if is_zettel {
        let title = parsed_fm.title().unwrap_or_else(|| {
            content
                .lines()
                .skip(parsed_fm.body_start_line)
                .find_map(|l| l.trim().strip_prefix("# ").map(|t| t.trim().to_string()))
                .unwrap_or_else(|| note_stem_title(path))
        });
        let norm_key = normalize_node_key(&title);
        let aliases_joined = parsed_fm.aliases().join("\n");
        conn.prepare_cached(
            "INSERT OR REPLACE INTO nodes (norm_key, zettel_id, title, kind, path, aliases)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?
        .execute(params![
            norm_key,
            stable_id,
            title,
            NodeKind::Zettel.as_str(),
            path_str,
            aliases_joined
        ])?;

        let fm_tags = parsed_fm.tags();
        if !fm_tags.is_empty() {
            let source_docid = entries.first().map(|e| e.docid.as_str()).unwrap_or("");
            let mut virt_stmt = conn.prepare_cached(
                "INSERT OR IGNORE INTO nodes (norm_key, zettel_id, title, kind, path, aliases)
                 VALUES (?1, NULL, ?2, ?3, NULL, '')",
            )?;
            let mut tag_link_stmt = conn.prepare_cached(
                "INSERT INTO links (source_docid, source_path, source_line, source_text, parent_text, target_norm, target_raw, kind)
                 VALUES (?1, ?2, ?3, ?4, '', ?5, ?6, 'tag')",
            )?;
            for raw_tag in &fm_tags {
                let tag_title = raw_tag.trim().trim_start_matches('#').trim();
                let tag_norm = normalize_node_key(tag_title);
                if tag_norm.is_empty() {
                    continue;
                }
                virt_stmt.execute(params![tag_norm, tag_title, NodeKind::Virtual.as_str()])?;
                tag_link_stmt.execute(params![
                    source_docid,
                    path_str,
                    1u32,
                    title,
                    tag_norm,
                    tag_title,
                ])?;
            }
        }
    } else if let Some(date) = file_date(path) {
        let title = date.format("%Y-%m-%d").to_string();
        let norm_key = normalize_node_key(&title);
        conn.prepare_cached(
            "INSERT OR REPLACE INTO nodes (norm_key, zettel_id, title, kind, path, aliases)
             VALUES (?1, NULL, ?2, ?3, ?4, '')",
        )?
        .execute(params![norm_key, title, NodeKind::Daily.as_str(), path_str])?;
    }

    let lines: Vec<&str> = content.lines().collect();
    let blocks = parse_blocks(content, path);
    let mut line_map: HashMap<u32, &str> = HashMap::with_capacity(blocks.len());
    for block in &blocks {
        line_map.insert(block.line, &block.text);
    }

    {
        let mut link_stmt = conn.prepare_cached(
            "INSERT INTO links (source_docid, source_path, source_line, source_text, parent_text, child_text, target_norm, target_raw, kind)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )?;
        let mut edge_stmt = conn.prepare_cached(
            "INSERT OR IGNORE INTO edges (src_path, src_line, kind, dst, dst_path)
             VALUES (?1, ?2, ?3, ?4, NULL)",
        )?;
        let mut virt_stmt = conn.prepare_cached(
            "INSERT OR IGNORE INTO nodes (norm_key, zettel_id, title, kind, path, aliases)
             VALUES (?1, NULL, ?2, ?3, NULL, '')",
        )?;
        for block in &blocks {
            let parent_text = block
                .parent_line
                .and_then(|pl| line_map.get(&pl).copied())
                .unwrap_or("");
            let links = extract_links(&block.text);
            if links.is_empty() {
                continue;
            }
            let child_text = collect_immediate_children_str(&lines, block.line).join("\n");
            for link in links {
                let target_norm = normalize_node_key(&link.target);
                if target_norm.is_empty() {
                    continue;
                }
                let kind_str = match link.kind {
                    LinkKind::Wikilink => "wikilink",
                    LinkKind::Tag => "tag",
                    LinkKind::Mention => "mention",
                };
                link_stmt.execute(params![
                    block.docid,
                    path_str,
                    block.line,
                    block.text,
                    parent_text,
                    child_text,
                    target_norm,
                    link.target,
                    kind_str,
                ])?;
                edge_stmt.execute(params![rel_path, block.line, kind_str, target_norm])?;
                virt_stmt.execute(params![
                    target_norm,
                    link.target,
                    NodeKind::Virtual.as_str()
                ])?;
            }
        }
    }

    let fenced_lines = collect_fenced_lines(&lines, fm_body_start);

    index_file_tasks_conn(conn, path, path_str, &lines, fm_body_start, &fenced_lines)?;
    index_file_meetings_conn(conn, path, path_str, &lines, entries)?;
    index_file_urls_conn(
        conn,
        path,
        path_str,
        entries,
        &blocks,
        &line_map,
        &fenced_lines,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::apply_frecency;

    #[test]
    fn sanitize_words_and_phrases() {
        let both = "((\"b\" OR \"b\"*) AND (\"a\" OR \"a\"*))";
        assert_eq!(
            sanitize_fts_query("b a"),
            format!("(\"b a\" OR \"b a\"*) OR {both}")
        );
        assert_eq!(
            sanitize_fts_query("b & a"),
            format!("(\"b & a\" OR \"b & a\"*) OR {both}")
        );
        assert_eq!(sanitize_fts_query("\"b a\""), "\"b a\"");
        assert_eq!(sanitize_fts_query("b"), "(\"b\" OR \"b\"*)");
        // Quotes around separate terms are not one phrase.
        assert_eq!(
            sanitize_fts_query("\"b\" OR \"a\""),
            "\"\"\"b\"\"\" OR \"\"\"a\"\"\""
        );
        assert_eq!(sanitize_fts_query("foo/"), "\"foo/\"");
        assert_eq!(sanitize_fts_query(""), "\"\"");
    }

    #[test]
    fn only_plain_words_have_a_side_by_side_form() {
        use crate::store::side_by_side_query;
        for plain in ["a b", "a - b", "a --b"] {
            assert!(side_by_side_query(plain).is_some(), "{plain}");
        }
        for other in ["a", "a -", "a OR b", "a -b", "\"a b\"", ""] {
            assert!(side_by_side_query(other).is_none(), "{other}");
        }
    }

    #[test]
    fn sanitize_or() {
        assert_eq!(
            sanitize_fts_query("standup OR kubernetes"),
            "(\"standup\" OR \"standup\"*) OR (\"kubernetes\" OR \"kubernetes\"*)"
        );
        assert_eq!(sanitize_fts_query("OR OR OR"), "\"\"");
        assert_eq!(sanitize_fts_query("-neg"), "(\"-neg\" OR \"-neg\"*)");
        assert_eq!(
            sanitize_fts_query("-neg alpha"),
            "(\"alpha\" OR \"alpha\"*) NOT \"neg\""
        );
        assert_eq!(
            sanitize_fts_query("alpha OR beta -gamma -delta"),
            "((\"alpha\" OR \"alpha\"*) OR (\"beta\" OR \"beta\"*)) NOT \"gamma\" NOT \"delta\""
        );
    }

    #[test]
    fn whole_word_and_heading_edge_cases() {
        assert_eq!(find_whole_word_case_insensitive("hello", ""), None);
        assert_eq!(find_whole_word_case_insensitive("hello", "   "), None);
        assert_eq!(
            find_whole_word_case_insensitive("café 🚀 rust", "rust"),
            Some((11, 15))
        );
        assert_eq!(find_whole_word_case_insensitive("éRust", "rust"), None);
        assert_eq!(
            find_whole_word_case_insensitive("café 🚀", "café"),
            Some((0, 5))
        );
        assert!(!line_contains_unlinked_term(
            "# Rust heading",
            "Rust",
            "Rust",
            &[]
        ));
        assert!(line_contains_unlinked_term(
            "#Rust tag line",
            "Rust",
            "Other",
            &[]
        ));
        assert!(line_contains_unlinked_term(
            "Using AI tools",
            "AI",
            "AI",
            &[]
        ));
        assert!(!line_contains_unlinked_term(
            "Lowercase it word",
            "IT",
            "IT",
            &[]
        ));
    }

    #[test]
    fn frecency_preserves_best_match_first() {
        let mut docs = vec![
            FindHit {
                docid: "aaa".into(),
                path: PathBuf::from("a.md"),
                title: "weak".into(),
                body: "weak".into(),
                line_start: 1,
                line_end: 1,
                created_at: chrono::Local::now().to_rfc3339(),
                score: -2.0,
            },
            FindHit {
                docid: "bbb".into(),
                path: PathBuf::from("b.md"),
                title: "strong".into(),
                body: "strong".into(),
                line_start: 1,
                line_end: 1,
                created_at: chrono::Local::now().to_rfc3339(),
                score: -10.0,
            },
        ];
        apply_frecency(&mut docs);
        docs.sort_by(|a, b| {
            a.score
                .partial_cmp(&b.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        assert!(docs[0].score < docs[1].score);
        assert_eq!(docs[0].body, "strong");
    }
}
