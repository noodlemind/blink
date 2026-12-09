use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use blink_core::frontmatter::parse_yaml_frontmatter;
use blink_core::fs_safe::compute_rev;
use blink_core::markdown::{
    compute_docid, extract_links, extract_title, file_date, file_date_iso, is_zettel_content,
    leading_spaces, normalize_node_key, note_stem_title, parse_blocks, parse_entries,
    parse_frontmatter, strip_inline_code, unwrap_node_target,
};
use blink_core::{
    CoreError, DerivedIndex, Entry, FindHit, FindPort, FindQuery, FindScope, LinkKind, ReadPort,
    ReadRequest,
};
use rusqlite::types::Value as SqlValue;
use rusqlite::{params, Connection};

pub const SCHEMA_VERSION: i32 = 9;

const SCHEMA_SQL: &str = r"
CREATE TABLE IF NOT EXISTS documents (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  docid TEXT NOT NULL,
  path TEXT NOT NULL,
  title TEXT NOT NULL,
  body TEXT NOT NULL,
  line_start INTEGER NOT NULL,
  line_end INTEGER NOT NULL,
  created_at TEXT NOT NULL,
  active INTEGER NOT NULL DEFAULT 1
);

CREATE INDEX IF NOT EXISTS idx_documents_path ON documents(path);
CREATE INDEX IF NOT EXISTS idx_documents_docid ON documents(docid);
CREATE INDEX IF NOT EXISTS idx_documents_active_created ON documents(active, created_at DESC, line_start DESC);

CREATE TABLE IF NOT EXISTS indexed_files (
  path TEXT PRIMARY KEY,
  mtime_ns INTEGER NOT NULL,
  ctime_ns INTEGER NOT NULL DEFAULT 0,
  size_bytes INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS nodes (
  norm_key TEXT PRIMARY KEY,
  zettel_id TEXT,
  title TEXT NOT NULL,
  kind TEXT NOT NULL,
  path TEXT,
  aliases TEXT NOT NULL DEFAULT ''
);

CREATE INDEX IF NOT EXISTS idx_nodes_path ON nodes(path);
CREATE INDEX IF NOT EXISTS idx_nodes_zettel_id ON nodes(zettel_id);

CREATE TABLE IF NOT EXISTS links (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  source_docid TEXT NOT NULL,
  source_path TEXT NOT NULL,
  source_line INTEGER NOT NULL,
  source_text TEXT NOT NULL,
  parent_text TEXT NOT NULL DEFAULT '',
  child_text TEXT NOT NULL DEFAULT '',
  target_norm TEXT NOT NULL,
  target_raw TEXT NOT NULL,
  kind TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_links_target ON links(target_norm);
CREATE INDEX IF NOT EXISTS idx_links_source_path ON links(source_path);

CREATE TABLE IF NOT EXISTS tasks (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  path TEXT NOT NULL,
  line INTEGER NOT NULL,
  done INTEGER NOT NULL,
  priority INTEGER,
  text TEXT NOT NULL,
  ref_id TEXT NOT NULL,
  file_date TEXT,
  due_date TEXT
);

CREATE INDEX IF NOT EXISTS idx_tasks_done_date ON tasks(done, file_date);
CREATE INDEX IF NOT EXISTS idx_tasks_path ON tasks(path);
CREATE INDEX IF NOT EXISTS idx_tasks_ref ON tasks(ref_id);

CREATE TABLE IF NOT EXISTS meetings (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  path TEXT NOT NULL,
  line_start INTEGER NOT NULL,
  line_end INTEGER NOT NULL,
  docid TEXT NOT NULL,
  title TEXT NOT NULL,
  raw_title TEXT NOT NULL,
  norm_title TEXT NOT NULL,
  date TEXT NOT NULL,
  time_label TEXT,
  prep_line INTEGER,
  notes_line INTEGER,
  prep_count INTEGER NOT NULL,
  notes_count INTEGER NOT NULL,
  ended INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_meetings_date ON meetings(date);
CREATE INDEX IF NOT EXISTS idx_meetings_norm ON meetings(norm_title);
CREATE INDEX IF NOT EXISTS idx_meetings_path ON meetings(path);

CREATE TABLE IF NOT EXISTS urls (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  docid TEXT NOT NULL,
  path TEXT NOT NULL,
  line INTEGER NOT NULL,
  url TEXT NOT NULL,
  label TEXT,
  context TEXT NOT NULL,
  created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_urls_path ON urls(path);

CREATE TABLE IF NOT EXISTS files (
  rowid INTEGER PRIMARY KEY,
  path TEXT UNIQUE NOT NULL,
  rel_path TEXT UNIQUE NOT NULL,
  stable_id TEXT,
  rev TEXT NOT NULL,
  title TEXT NOT NULL,
  body TEXT NOT NULL,
  fm_text TEXT NOT NULL,
  fm_json TEXT NOT NULL,
  mtime_ns INTEGER NOT NULL,
  size_bytes INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_files_stable_id ON files(stable_id) WHERE stable_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS fm_scalar (
  path TEXT NOT NULL,
  key TEXT NOT NULL,
  value TEXT NOT NULL,
  value_type TEXT NOT NULL,
  ord INTEGER NOT NULL,
  PRIMARY KEY (path, key, ord)
);

CREATE INDEX IF NOT EXISTS idx_fm_kv ON fm_scalar(key, value);

CREATE TABLE IF NOT EXISTS edges (
  src_path TEXT NOT NULL,
  src_line INTEGER NOT NULL DEFAULT 0,
  kind TEXT NOT NULL,
  dst TEXT NOT NULL,
  dst_path TEXT,
  PRIMARY KEY (src_path, src_line, kind, dst)
);

CREATE INDEX IF NOT EXISTS idx_edges_dst ON edges(dst, kind);
CREATE INDEX IF NOT EXISTS idx_edges_dst_path ON edges(dst_path, kind);
CREATE INDEX IF NOT EXISTS idx_edges_src ON edges(src_path, kind);

CREATE VIRTUAL TABLE IF NOT EXISTS files_fts USING fts5(
  title, body, fm_text,
  content='files',
  content_rowid='rowid',
  tokenize='unicode61 remove_diacritics 2'
);

CREATE TRIGGER IF NOT EXISTS files_ai AFTER INSERT ON files BEGIN
  INSERT INTO files_fts(rowid, title, body, fm_text)
    VALUES (new.rowid, new.title, new.body, new.fm_text);
END;

CREATE TRIGGER IF NOT EXISTS files_ad AFTER DELETE ON files BEGIN
  INSERT INTO files_fts(files_fts, rowid, title, body, fm_text)
    VALUES('delete', old.rowid, old.title, old.body, old.fm_text);
END;

CREATE TRIGGER IF NOT EXISTS files_au AFTER UPDATE ON files BEGIN
  INSERT INTO files_fts(files_fts, rowid, title, body, fm_text)
    VALUES('delete', old.rowid, old.title, old.body, old.fm_text);
  INSERT INTO files_fts(rowid, title, body, fm_text)
    VALUES (new.rowid, new.title, new.body, new.fm_text);
END;

CREATE VIRTUAL TABLE IF NOT EXISTS documents_fts USING fts5(
  title, body,
  content='documents',
  content_rowid='id',
  tokenize='porter unicode61 remove_diacritics 2'
);

CREATE TRIGGER IF NOT EXISTS documents_ai AFTER INSERT ON documents BEGIN
  INSERT INTO documents_fts(rowid, title, body) VALUES (new.id, new.title, new.body);
END;

CREATE TRIGGER IF NOT EXISTS documents_ad AFTER DELETE ON documents BEGIN
  INSERT INTO documents_fts(documents_fts, rowid, title, body)
    VALUES('delete', old.id, old.title, old.body);
END;

CREATE TRIGGER IF NOT EXISTS documents_au AFTER UPDATE ON documents BEGIN
  INSERT INTO documents_fts(documents_fts, rowid, title, body)
    VALUES('delete', old.id, old.title, old.body);
  INSERT INTO documents_fts(rowid, title, body) VALUES (new.id, new.title, new.body);
END;
";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Zettel,
    Daily,
    Virtual,
}

impl NodeKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Zettel => "zettel",
            Self::Daily => "daily",
            Self::Virtual => "virtual",
        }
    }

    fn from_str(s: &str) -> Self {
        match s {
            "zettel" => Self::Zettel,
            "daily" => Self::Daily,
            _ => Self::Virtual,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeSummary {
    pub norm_key: String,
    pub zettel_id: Option<String>,
    pub title: String,
    pub kind: NodeKind,
    pub path: Option<PathBuf>,
    pub aliases: Vec<String>,
    pub backlink_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BacklinkHit {
    pub source_docid: String,
    pub source_path: PathBuf,
    pub source_label: String,
    pub source_line: u32,
    pub parent_text: String,
    pub line_text: String,
    pub child_lines: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnlinkedHit {
    pub docid: String,
    pub path: PathBuf,
    pub source_label: String,
    pub line: u32,
    pub line_text: String,
    pub matched_term: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedTask {
    pub path: PathBuf,
    pub line: u32,
    pub done: bool,
    pub priority: Option<u8>,
    pub text: String,
    pub ref_id: String,
    pub file_date: Option<String>,
    pub due_date: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedMeeting {
    pub path: PathBuf,
    pub line_start: u32,
    pub line_end: u32,
    pub docid: String,
    pub title: String,
    pub raw_title: String,
    pub norm_title: String,
    pub date: String,
    pub time_label: Option<String>,
    pub prep_line: Option<u32>,
    pub notes_line: Option<u32>,
    pub prep_count: u32,
    pub notes_count: u32,
    pub ended: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedUrl {
    pub docid: String,
    pub path: PathBuf,
    pub line: u32,
    pub url: String,
    pub label: Option<String>,
    pub context: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IndexedFileHit {
    pub path: PathBuf,
    pub rel_path: String,
    pub stable_id: Option<String>,
    pub rev: String,
    pub title: String,
    pub fm_json: String,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedEdge {
    pub src_path: String,
    pub src_line: u32,
    pub kind: String,
    pub dst: String,
    pub dst_path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeDirection {
    Out,
    In,
    Both,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedGraphNode {
    pub rel_path: String,
    pub stable_id: Option<String>,
    pub title: String,
    pub fm_json: String,
}

#[derive(Debug, Clone)]
pub struct IndexedGraphSnapshot {
    pub nodes: Vec<IndexedGraphNode>,
    pub edges: Vec<IndexedEdge>,
    pub aliases: Vec<(String, String)>,
}

pub fn edge_kind_matches(edge_kind: &str, filter_kinds: &[String]) -> bool {
    if filter_kinds.is_empty() {
        return true;
    }
    let ek = edge_kind.trim().to_ascii_lowercase();
    filter_kinds.iter().any(|raw| {
        let f = raw.trim().to_ascii_lowercase();
        if f.is_empty() {
            false
        } else if let Some(prefix) = f.strip_suffix('*') {
            ek.starts_with(prefix)
        } else {
            ek == f
        }
    })
}

pub type NodeBundle = (Option<NodeSummary>, Vec<BacklinkHit>, Vec<UnlinkedHit>);

#[derive(Debug)]
pub enum IndexError {
    Sqlite(rusqlite::Error),
    Core(CoreError),
    Io(std::io::Error),
}

impl fmt::Display for IndexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(err) => write!(f, "sqlite index error: {err}"),
            Self::Core(err) => write!(f, "{err}"),
            Self::Io(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for IndexError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Sqlite(err) => Some(err),
            Self::Core(err) => Some(err),
            Self::Io(err) => Some(err),
        }
    }
}

impl From<rusqlite::Error> for IndexError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Sqlite(err)
    }
}

impl From<CoreError> for IndexError {
    fn from(err: CoreError) -> Self {
        Self::Core(err)
    }
}

impl From<std::io::Error> for IndexError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub files_reindexed: u32,
    pub files_removed: u32,
    pub rebuilt: bool,
}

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

        for old_path in existing.keys() {
            if !disk_map.contains_key(old_path) {
                store.delete_file_rows(old_path)?;
                store.delete_file_meta(old_path)?;
                report.files_removed += 1;
            }
        }

        for (path_str, (path, mtime_ns, ctime_ns, size_bytes)) in &disk_map {
            let needs_update = existing.get(path_str).is_none_or(|&(old_m, old_c, old_s)| {
                old_m != *mtime_ns || old_c != *ctime_ns || old_s != *size_bytes
            });
            if needs_update {
                index_single_file(store, reader, path, *mtime_ns, *ctime_ns, *size_bytes)?;
                report.files_reindexed += 1;
            }
        }

        if report.files_removed > 0 || report.files_reindexed > 0 {
            store.prune_orphan_virtual_nodes()?;
            resolve_edge_destinations_conn(&store.conn)?;
        }

        state.last_sync = Some(Instant::now());
        Ok(report)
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
            let mut stmt = store
                .conn
                .prepare("SELECT path FROM files WHERE stable_id = ?1 ORDER BY rel_path ASC LIMIT 1")?;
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

            if trimmed_query.is_some() {
                sql.push_str(
                    " ORDER BY bm25(files_fts, 10.0, 1.0, 4.0) ASC, f.mtime_ns DESC, f.rel_path ASC LIMIT ?",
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

            // Seed with canonical rel_path, stable_id, and normalized title if resolvable, plus raw target & normalized key.
            if let Some(rel) = resolve_file_rel_conn(&store.conn, trimmed)? {
                if seen_nodes.insert(rel.clone()) {
                    frontier.push(rel.clone());
                }
                let mut fstmt = store.conn.prepare(
                    "SELECT stable_id, title FROM files WHERE rel_path = ?1 LIMIT 1",
                )?;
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

            for _ in 0..max_depth {
                if frontier.is_empty() {
                    break;
                }
                let mut next_frontier = Vec::new();
                for node in &frontier {
                    let mut stmt = store.conn.prepare(sql)?;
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

    pub fn load_graph_snapshot(&self, reader: &dyn ReadPort) -> Result<IndexedGraphSnapshot, IndexError> {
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
                let mut stmt = store.conn.prepare(
                    "SELECT stable_id, title FROM files WHERE rel_path = ?1 LIMIT 1",
                )?;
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
            for cand in &candidates {
                let mut stmt = store.conn.prepare(
                    "SELECT src_path FROM edges
                     WHERE kind = 'fm:supersedes' AND (dst = ?1 OR dst_path = ?1)
                     ORDER BY src_path ASC",
                )?;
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
            let mut cache = HashMap::new();
            linked_references_with_store(store, reader, title, aliases, &mut cache)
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
            unlinked_references_with_store(store, reader, title, aliases, exclude_path, limit)
        })
    }

    pub fn open_node_bundle(
        &self,
        reader: &dyn ReadPort,
        target: &str,
        unlinked_limit: u32,
    ) -> Result<NodeBundle, IndexError> {
        self.with_synced_store(reader, |store| {
            let Some(node) = store.resolve_node(target)? else {
                return Ok((None, Vec::new(), Vec::new()));
            };
            let mut cache = HashMap::new();
            let linked = linked_references_with_store(
                store,
                reader,
                &node.title,
                &node.aliases,
                &mut cache,
            )?;
            let unlinked = unlinked_references_with_store(
                store,
                reader,
                &node.title,
                &node.aliases,
                node.path.as_deref(),
                unlinked_limit,
            )?;
            Ok((Some(node), linked, unlinked))
        })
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
            let mut cache = HashMap::new();
            let mut hits = if let Some(node) = store.resolve_node(node_key)? {
                linked_references_with_store(store, reader, &node.title, &node.aliases, &mut cache)?
            } else {
                let matching = store.list_nodes(node_key, 10)?;
                if matching.is_empty() {
                    linked_references_with_store(store, reader, node_key, &[], &mut cache)?
                } else {
                    let mut collected = Vec::new();
                    let mut seen = HashSet::new();
                    for node in matching {
                        for hit in linked_references_with_store(
                            store,
                            reader,
                            &node.title,
                            &node.aliases,
                            &mut cache,
                        )? {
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
            let entries = parse_entries(&content, &file);
            let path_str = file.to_string_lossy().to_string();
            let (mtime_ns, ctime_ns, size_bytes) = file_fingerprint(&file)?;

            for entry in &entries {
                tx.execute(
                    "INSERT INTO documents (docid, path, title, body, line_start, line_end, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        entry.docid,
                        path_str,
                        entry.title,
                        entry.body,
                        entry.line_start,
                        entry.line_end,
                        entry.created_at,
                    ],
                )?;
                total += 1;
            }

            index_file_graph_tx(
                &tx,
                &file,
                &path_str,
                &rel_path,
                &rev,
                &content,
                mtime_ns,
                size_bytes,
            )?;

            tx.execute(
                "INSERT OR REPLACE INTO indexed_files (path, mtime_ns, ctime_ns, size_bytes)
                 VALUES (?1, ?2, ?3, ?4)",
                params![path_str, mtime_ns, ctime_ns, size_bytes],
            )?;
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
            delete_file_rows_conn(&tx, &path_str)?;
            tx.execute(
                "DELETE FROM indexed_files WHERE path = ?1",
                params![path_str],
            )?;
            tx.commit()?;
            store.prune_orphan_virtual_nodes()?;
            resolve_edge_destinations_conn(&store.conn)?;
            return Ok(0);
        }

        let (mtime_ns, ctime_ns, size_bytes) = file_fingerprint(path)?;
        let n = index_single_file(store, reader, path, mtime_ns, ctime_ns, size_bytes)?;
        store.prune_orphan_virtual_nodes()?;
        resolve_edge_destinations_conn(&store.conn)?;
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
    _reader: &dyn ReadPort,
    title: &str,
    aliases: &[String],
    _cache: &mut HashMap<PathBuf, Vec<String>>,
) -> Result<Vec<BacklinkHit>, IndexError> {
    store.linked_references(title, aliases).map_err(Into::into)
}

fn unlinked_references_with_store(
    store: &Store,
    _reader: &dyn ReadPort,
    title: &str,
    aliases: &[String],
    exclude_path: Option<&Path>,
    limit: u32,
) -> Result<Vec<UnlinkedHit>, IndexError> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let mut terms: Vec<String> = Vec::new();
    if title.trim().chars().count() >= 3 {
        terms.push(title.trim().to_string());
    }
    for alias in aliases {
        if alias.trim().chars().count() >= 3 {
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
                if !seen_lines.insert((doc.path.clone(), line_no)) {
                    continue;
                }
                if line_contains_unlinked_term(line, &term, title, aliases) {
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

fn index_single_file(
    store: &Store,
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
    let entries = parse_entries(&content, path);

    let tx = store.conn.unchecked_transaction()?;
    delete_file_rows_conn(&tx, &path_str)?;
    let mut total = 0u32;
    for entry in &entries {
        insert_entry_conn(&tx, entry)?;
        total += 1;
    }
    index_file_graph_conn(
        &tx,
        path,
        &path_str,
        &rel_path,
        &rev,
        &content,
        mtime_ns,
        size_bytes,
    )?;
    tx.execute(
        "INSERT OR REPLACE INTO indexed_files (path, mtime_ns, ctime_ns, size_bytes)
         VALUES (?1, ?2, ?3, ?4)",
        params![path_str, mtime_ns, ctime_ns, size_bytes],
    )?;
    tx.commit()?;
    Ok(total)
}

#[allow(clippy::too_many_arguments)]
fn index_file_graph_tx(
    tx: &rusqlite::Transaction<'_>,
    path: &Path,
    path_str: &str,
    rel_path: &str,
    rev: &str,
    content: &str,
    mtime_ns: i64,
    size_bytes: i64,
) -> rusqlite::Result<()> {
    index_file_graph_conn(
        tx, path, path_str, rel_path, rev, content, mtime_ns, size_bytes,
    )
}

#[allow(clippy::too_many_arguments)]
fn index_file_graph_conn(
    conn: &Connection,
    path: &Path,
    path_str: &str,
    rel_path: &str,
    rev: &str,
    content: &str,
    mtime_ns: i64,
    size_bytes: i64,
) -> rusqlite::Result<()> {
    let entries = parse_entries(content, path);
    let is_zettel = is_zettel_content(content, path);
    let parsed_fm = parse_yaml_frontmatter(content);
    let (fm, fm_body_start) = if is_zettel {
        parse_frontmatter(content)
    } else {
        (Default::default(), parsed_fm.body_start_line)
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

    conn.execute(
        "INSERT OR REPLACE INTO files (path, rel_path, stable_id, rev, title, body, fm_text, fm_json, mtime_ns, size_bytes)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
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
        ],
    )?;

    for (key, val) in &parsed_fm.entries {
        let scalars = val.scalar_strings();
        for (ord, (scalar_val, val_type)) in scalars.iter().enumerate() {
            conn.execute(
                "INSERT OR REPLACE INTO fm_scalar (path, key, value, value_type, ord)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![rel_path, key, scalar_val, val_type, ord as i64],
            )?;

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
                conn.execute(
                    "INSERT OR IGNORE INTO edges (src_path, src_line, kind, dst, dst_path)
                     VALUES (?1, 0, ?2, ?3, NULL)",
                    params![rel_path, format!("fm:{key_lower}"), target_norm],
                )?;
            }
            if key_lower == "tags" {
                let tag_norm = normalize_node_key(trimmed_val.trim_start_matches('#'));
                if !tag_norm.is_empty() {
                    conn.execute(
                        "INSERT OR IGNORE INTO edges (src_path, src_line, kind, dst, dst_path)
                         VALUES (?1, 0, 'tag', ?2, NULL)",
                        params![rel_path, tag_norm],
                    )?;
                }
            } else if !emitted_wikilink
                && !trimmed_val.is_empty()
                && ((trimmed_val.ends_with(".md") && !trimmed_val.contains(char::is_whitespace))
                    || matches!(
                        key_lower.as_str(),
                        "supersedes" | "superseded_by" | "parent" | "related"
                    ))
            {
                let dst = if trimmed_val.ends_with(".md") && !trimmed_val.contains(char::is_whitespace)
                {
                    trimmed_val.to_string()
                } else {
                    normalize_node_key(unwrap_node_target(trimmed_val))
                };
                if !dst.is_empty() {
                    conn.execute(
                        "INSERT OR IGNORE INTO edges (src_path, src_line, kind, dst, dst_path)
                         VALUES (?1, 0, ?2, ?3, NULL)",
                        params![rel_path, format!("fm:{key_lower}"), dst],
                    )?;
                }
            }
        }
    }

    if is_zettel {
        let title = fm.title.unwrap_or_else(|| {
            content
                .lines()
                .find_map(|l| l.trim().strip_prefix("# ").map(|t| t.trim().to_string()))
                .unwrap_or_else(|| note_stem_title(path))
        });
        let norm_key = normalize_node_key(&title);
        let aliases_joined = fm.aliases.join("\n");
        conn.execute(
            "INSERT OR REPLACE INTO nodes (norm_key, zettel_id, title, kind, path, aliases)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                norm_key,
                fm.id,
                title,
                NodeKind::Zettel.as_str(),
                path_str,
                aliases_joined
            ],
        )?;

        if !fm.tags.is_empty() {
            let source_docid = entries.first().map(|e| e.docid.as_str()).unwrap_or("");
            for raw_tag in &fm.tags {
                let tag_title = raw_tag.trim().trim_start_matches('#').trim();
                let tag_norm = normalize_node_key(tag_title);
                if tag_norm.is_empty() {
                    continue;
                }
                conn.execute(
                    "INSERT OR IGNORE INTO nodes (norm_key, zettel_id, title, kind, path, aliases)
                     VALUES (?1, NULL, ?2, ?3, NULL, '')",
                    params![tag_norm, tag_title, NodeKind::Virtual.as_str()],
                )?;
                conn.execute(
                    "INSERT INTO links (source_docid, source_path, source_line, source_text, parent_text, target_norm, target_raw, kind)
                     VALUES (?1, ?2, ?3, ?4, '', ?5, ?6, 'tag')",
                    params![
                        source_docid,
                        path_str,
                        1u32,
                        title,
                        tag_norm,
                        tag_title,
                    ],
                )?;
            }
        }
    } else if let Some(date) = file_date(path) {
        let title = date.format("%Y-%m-%d").to_string();
        let norm_key = normalize_node_key(&title);
        conn.execute(
            "INSERT OR REPLACE INTO nodes (norm_key, zettel_id, title, kind, path, aliases)
             VALUES (?1, NULL, ?2, ?3, ?4, '')",
            params![norm_key, title, NodeKind::Daily.as_str(), path_str],
        )?;
    }

    let lines: Vec<&str> = content.lines().collect();
    let blocks = parse_blocks(content, path);
    let mut line_map: HashMap<u32, &str> = HashMap::with_capacity(blocks.len());
    for block in &blocks {
        line_map.insert(block.line, &block.text);
    }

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
            conn.execute(
                "INSERT INTO links (source_docid, source_path, source_line, source_text, parent_text, child_text, target_norm, target_raw, kind)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    block.docid,
                    path_str,
                    block.line,
                    block.text,
                    parent_text,
                    child_text,
                    target_norm,
                    link.target,
                    kind_str,
                ],
            )?;

            conn.execute(
                "INSERT OR IGNORE INTO edges (src_path, src_line, kind, dst, dst_path)
                 VALUES (?1, ?2, ?3, ?4, NULL)",
                params![rel_path, block.line, kind_str, target_norm],
            )?;

            conn.execute(
                "INSERT OR IGNORE INTO nodes (norm_key, zettel_id, title, kind, path, aliases)
                 VALUES (?1, NULL, ?2, ?3, NULL, '')",
                params![target_norm, link.target, NodeKind::Virtual.as_str()],
            )?;
        }
    }

    let fenced_lines = collect_fenced_lines(&lines, fm_body_start);

    index_file_tasks_conn(conn, path, path_str, &lines, fm_body_start, &fenced_lines)?;
    index_file_meetings_conn(conn, path, path_str, &lines, &entries)?;
    index_file_urls_conn(
        conn,
        path,
        path_str,
        &entries,
        &blocks,
        &line_map,
        &fenced_lines,
    )?;

    Ok(())
}

fn collect_fenced_lines(lines: &[&str], start_idx: usize) -> HashSet<u32> {
    let mut fenced = HashSet::new();
    let mut in_fence = false;
    for (idx, line) in lines.iter().enumerate().skip(start_idx) {
        let trimmed = line.trim_start();
        let after_bullet = strip_bullet(trimmed).map_or(trimmed, str::trim_start);
        if after_bullet.starts_with("```") {
            fenced.insert((idx + 1) as u32);
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            fenced.insert((idx + 1) as u32);
        }
    }
    fenced
}

fn index_file_tasks_conn(
    conn: &Connection,
    path: &Path,
    path_str: &str,
    lines: &[&str],
    start_idx: usize,
    fenced_lines: &HashSet<u32>,
) -> rusqlite::Result<()> {
    let file_date_str = file_date(path).map(|d| d.format("%Y-%m-%d").to_string());
    let mut stmt = conn.prepare_cached(
        "INSERT INTO tasks (path, line, done, priority, text, ref_id, file_date, due_date)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )?;

    for (idx, line) in lines.iter().enumerate().skip(start_idx) {
        let line_no = (idx + 1) as u32;
        if fenced_lines.contains(&line_no) {
            continue;
        }
        let Some((done, text, persisted_ref)) = parse_checkbox_line_with_ref(line) else {
            continue;
        };
        let priority = parse_checkbox_priority(&text).map(i64::from);
        let ref_id = persisted_ref
            .map(|id| id.to_ascii_lowercase())
            .unwrap_or_else(|| compute_docid(path, line_no, ""));
        let due_date = extract_first_due_date(&text);
        stmt.execute(params![
            path_str,
            line_no,
            i64::from(done),
            priority,
            text,
            ref_id,
            file_date_str,
            due_date,
        ])?;
    }

    Ok(())
}

fn strip_bullet(line: &str) -> Option<&str> {
    for bullet in ["-", "*", "+"] {
        if let Some(rest) = line.strip_prefix(bullet) {
            if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
                return Some(rest);
            }
        }
    }
    None
}

fn split_persisted_ref(label: &str) -> (&str, Option<&str>) {
    let Some(separator) = label.rfind(char::is_whitespace) else {
        return (label, None);
    };
    let candidate = label[separator..].trim();
    let Some(ref_id) = candidate.strip_prefix('^') else {
        return (label, None);
    };
    if ref_id.len() != 16 || !ref_id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return (label, None);
    }
    (label[..separator].trim_end(), Some(ref_id))
}

fn parse_checkbox_line_with_ref(line: &str) -> Option<(bool, String, Option<String>)> {
    let after_bullet = strip_bullet(line.trim())?.trim_start();

    if let Some(label) = after_bullet.strip_prefix("[ ]") {
        let (text, ref_id) = split_persisted_ref(label.trim());
        if text.is_empty() {
            return None;
        }
        return Some((false, text.to_string(), ref_id.map(str::to_string)));
    }

    if let Some(label) = after_bullet
        .strip_prefix("[x]")
        .or_else(|| after_bullet.strip_prefix("[X]"))
    {
        let (text, ref_id) = split_persisted_ref(label.trim());
        if text.is_empty() {
            return None;
        }
        return Some((true, text.to_string(), ref_id.map(str::to_string)));
    }

    None
}

fn parse_checkbox_priority(text: &str) -> Option<u8> {
    text.match_indices('#')
        .filter_map(|(index, _)| {
            let [b'#', b'p' | b'P', digit @ b'1'..=b'3'] = text.as_bytes().get(index..index + 3)?
            else {
                return None;
            };
            let left = text[..index].chars().next_back();
            let right = text[index + 3..].chars().next();
            let begins_tag = left.is_none_or(|ch| ch.is_whitespace() || "(,;:".contains(ch));
            let ends_tag = right.is_none_or(|ch| ch.is_whitespace() || ").,;:!?".contains(ch));
            (begins_tag && ends_tag).then_some(digit - b'0')
        })
        .next()
}

fn extract_first_due_date(text: &str) -> Option<String> {
    let mut pos = 0usize;
    while let Some(rel) = text[pos..].find("[[") {
        let start = pos + rel + 2;
        let Some(close_rel) = text[start..].find("]]") else {
            break;
        };
        let inner = text[start..start + close_rel].trim();
        if inner.len() == 10 && chrono::NaiveDate::parse_from_str(inner, "%Y-%m-%d").is_ok() {
            return Some(inner.to_string());
        }
        pos = start;
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MeetingSection {
    Prep,
    Notes,
}

fn index_file_meetings_conn(
    conn: &Connection,
    path: &Path,
    path_str: &str,
    lines: &[&str],
    entries: &[Entry],
) -> rusqlite::Result<()> {
    let Some(date) = file_date(path) else {
        return Ok(());
    };
    let date_str = date.format("%Y-%m-%d").to_string();
    let mut stmt = conn.prepare_cached(
        "INSERT INTO meetings (
            path, line_start, line_end, docid, title, raw_title, norm_title,
            date, time_label, prep_line, notes_line, prep_count, notes_count, ended
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
    )?;

    for entry in entries {
        let first_idx = entry.line_start.saturating_sub(1) as usize;
        let end_idx = (entry.line_end as usize).min(lines.len());
        let Some(&first_line) = lines.get(first_idx) else {
            continue;
        };
        let Some((raw_title, title, time_label, ended)) = parse_meeting_header_parts(first_line)
        else {
            continue;
        };
        let norm_title = normalize_node_key(&title);

        let root_indent = leading_spaces(first_line);
        let mut prep_line: Option<u32> = None;
        let mut notes_line: Option<u32> = None;
        let mut prep_count: u32 = 0;
        let mut notes_count: u32 = 0;
        let mut current_section: Option<MeetingSection> = None;

        for (idx, line) in lines.iter().enumerate().take(end_idx).skip(first_idx + 1) {
            if line.trim().is_empty() {
                continue;
            }
            let indent = leading_spaces(line);
            if indent <= root_indent {
                break;
            }
            if indent == root_indent + 2 {
                current_section = match_meeting_section(line);
                match current_section {
                    Some(MeetingSection::Prep) if prep_line.is_none() => {
                        prep_line = Some((idx + 1) as u32);
                    }
                    Some(MeetingSection::Notes) if notes_line.is_none() => {
                        notes_line = Some((idx + 1) as u32);
                    }
                    _ => {}
                }
                continue;
            }
            match current_section {
                Some(MeetingSection::Prep) => prep_count += 1,
                Some(MeetingSection::Notes) => notes_count += 1,
                None => {}
            }
        }

        stmt.execute(params![
            path_str,
            entry.line_start,
            entry.line_end,
            entry.docid,
            title,
            raw_title,
            norm_title,
            date_str,
            time_label,
            prep_line,
            notes_line,
            prep_count,
            notes_count,
            i64::from(ended),
        ])?;
    }

    Ok(())
}

fn parse_meeting_header_parts(first_line: &str) -> Option<(String, String, Option<String>, bool)> {
    let trimmed = first_line.trim();
    let mut s = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
        .unwrap_or(trimmed)
        .trim_start();

    let b = s.as_bytes();
    if b.len() >= 6
        && b[0].is_ascii_digit()
        && b[1].is_ascii_digit()
        && b[2] == b':'
        && b[3].is_ascii_digit()
        && b[4].is_ascii_digit()
        && b[5] == b' '
    {
        s = s[6..].trim_start();
    }

    if let Some(rest) = s
        .strip_prefix("[ ]")
        .or_else(|| s.strip_prefix("[x]"))
        .or_else(|| s.strip_prefix("[X]"))
    {
        if rest.is_empty() || rest.starts_with(char::is_whitespace) {
            s = rest.trim_start();
        }
    }

    let after_icon = s.strip_prefix('\u{1f4dd}')?.trim_start();
    if after_icon.is_empty() {
        return None;
    }

    let mut raw_title = after_icon;
    let mut time_label = None;
    let mut ended = false;

    if let Some(without_close) = raw_title.strip_suffix(')') {
        if let Some(open_idx) = without_close.rfind(" (") {
            let paren_inner = without_close[open_idx + 2..].trim();
            if paren_inner.eq_ignore_ascii_case("ended") {
                raw_title = without_close[..open_idx].trim();
                ended = true;
            }
        }
    }

    if let Some(without_close) = raw_title.strip_suffix(')') {
        if let Some(open_idx) = without_close.rfind(" (") {
            let paren_inner = &without_close[open_idx + 2..];
            if let Some((time_opt, has_end)) = parse_header_time_paren(paren_inner) {
                raw_title = without_close[..open_idx].trim();
                time_label = time_opt;
                ended |= has_end;
            }
        }
    }

    if raw_title.is_empty() {
        return None;
    }

    let title = unwrap_meeting_display_title(raw_title);
    Some((raw_title.to_string(), title, time_label, ended))
}

fn unwrap_meeting_display_title(raw_title: &str) -> String {
    let trimmed = raw_title.trim();
    if let Some(inner) = trimmed
        .strip_prefix("[[")
        .and_then(|s| s.strip_suffix("]]"))
    {
        if !inner.contains("[[") && !inner.contains("]]") && !inner.trim().is_empty() {
            return inner.trim().to_string();
        }
    }
    trimmed.to_string()
}

fn parse_time_token(token: &str) -> Option<String> {
    let lower = token.trim().to_ascii_lowercase();
    let (core, am_pm) = if let Some(s) = lower.strip_suffix("am") {
        (s, Some(false))
    } else if let Some(s) = lower.strip_suffix("pm") {
        (s, Some(true))
    } else {
        if !lower.contains(':') {
            return None;
        }
        (lower.as_str(), None)
    };

    if core.is_empty() {
        return None;
    }

    let (hour_str, min_str) = match core.split_once(':') {
        Some((h, m)) => (h, m),
        None => (core, "00"),
    };
    if hour_str.is_empty()
        || !hour_str.bytes().all(|b| b.is_ascii_digit())
        || min_str.len() != 2
        || !min_str.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }

    let mut hour: u32 = hour_str.parse().ok()?;
    let min: u32 = min_str.parse().ok()?;
    if min >= 60 {
        return None;
    }

    match am_pm {
        Some(is_pm) => {
            if hour == 0 || hour > 12 {
                return None;
            }
            if is_pm && hour < 12 {
                hour += 12;
            } else if !is_pm && hour == 12 {
                hour = 0;
            }
        }
        None => {
            if hour >= 24 {
                return None;
            }
        }
    }

    Some(format!("{hour:02}:{min:02}"))
}

fn parse_header_time_paren(inner: &str) -> Option<(Option<String>, bool)> {
    let trimmed = inner.trim();
    if let Some((start, end)) = trimmed.split_once('-') {
        let s = parse_time_token(start.trim())?;
        let e = parse_time_token(end.trim())?;
        if !e.is_empty() {
            return Some((Some(s), true));
        }
    }
    let s = parse_time_token(trimmed)?;
    Some((Some(s), false))
}

fn match_meeting_section(line: &str) -> Option<MeetingSection> {
    let trimmed = line.trim();
    let after_bullet = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
        .unwrap_or(trimmed)
        .trim();
    let clean = after_bullet.trim_end_matches(':').trim();
    if clean.eq_ignore_ascii_case("prep") {
        Some(MeetingSection::Prep)
    } else if clean.eq_ignore_ascii_case("notes") {
        Some(MeetingSection::Notes)
    } else {
        None
    }
}

fn index_file_urls_conn(
    conn: &Connection,
    path: &Path,
    path_str: &str,
    entries: &[Entry],
    blocks: &[blink_core::BlockNode],
    line_map: &HashMap<u32, &str>,
    fenced_lines: &HashSet<u32>,
) -> rusqlite::Result<()> {
    let fallback_created = entries
        .first()
        .map(|e| e.created_at.clone())
        .unwrap_or_else(|| file_date_iso(path));
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut stmt = conn.prepare_cached(
        "INSERT INTO urls (docid, path, line, url, label, context, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;

    for block in blocks {
        if fenced_lines.contains(&block.line) {
            continue;
        }
        let cleaned_inline = strip_inline_code(&block.text);
        let urls = extract_urls(&cleaned_inline);
        if urls.is_empty() {
            continue;
        }

        let parent_text = block
            .parent_line
            .and_then(|pl| line_map.get(&pl).copied())
            .map(strip_urls_for_context)
            .unwrap_or_default();
        let entry_meta = entries.iter().find(|e| e.docid == block.docid);
        let entry_title = entry_meta
            .map(|e| strip_persisted_ref_suffix(&e.title).to_string())
            .unwrap_or_default();
        let created_at = entry_meta
            .map(|e| e.created_at.clone())
            .unwrap_or_else(|| fallback_created.clone());
        let block_clean = strip_urls_for_context(&block.text);
        let context = if !block_clean.is_empty() {
            block_clean
        } else if !parent_text.is_empty() {
            parent_text
        } else {
            entry_title
        };

        for (url, label) in urls {
            if !seen.insert((block.docid.clone(), url.clone())) {
                continue;
            }
            stmt.execute(params![
                block.docid,
                path_str,
                block.line,
                url,
                label,
                context,
                created_at,
            ])?;
        }
    }

    Ok(())
}

fn extract_urls(text: &str) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let mut masked = text.to_string();

    let mut search_from = 0usize;
    while let Some(rel_open) = masked[search_from..].find('[') {
        let open = search_from + rel_open;
        let Some(rel_mid) = masked[open + 1..].find("](") else {
            break;
        };
        let mid = open + 1 + rel_mid;
        let raw_label = &masked[open + 1..mid];
        if raw_label.contains('[') || raw_label.contains(']') || raw_label.contains('\n') {
            search_from = open + 1;
            continue;
        }
        let url_start = mid + 2;
        if !(masked[url_start..].starts_with("http://")
            || masked[url_start..].starts_with("https://"))
        {
            search_from = open + 1;
            continue;
        }
        let Some(close) = find_balanced_paren_close(&masked, url_start) else {
            search_from = open + 1;
            continue;
        };
        let label = masked[open + 1..mid].trim();
        let url = masked[url_start..close].trim();
        if !url.is_empty() && !url.chars().any(char::is_whitespace) {
            out.push((
                url.to_string(),
                if label.is_empty() {
                    None
                } else {
                    Some(label.to_string())
                },
            ));
            let spaces = " ".repeat(close + 1 - open);
            masked.replace_range(open..=close, &spaces);
            search_from = close + 1;
        } else {
            search_from = open + 1;
        }
    }

    let mut idx = 0usize;
    while idx < masked.len() {
        let rest = &masked[idx..];
        let next_https = rest.find("https://");
        let next_http = rest.find("http://");
        let rel = match (next_https, next_http) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => break,
        };
        let abs_start = idx + rel;
        let mut abs_end = masked.len();
        for (off, ch) in masked[abs_start..].char_indices() {
            if ch.is_whitespace() || matches!(ch, '<' | '>' | '"' | '\'' | '`') {
                abs_end = abs_start + off;
                break;
            }
        }
        let raw = &masked[abs_start..abs_end];
        let trimmed = trim_bare_url_trailing(raw);
        if !trimmed.is_empty() && !out.iter().any(|(u, _)| u == trimmed) {
            out.push((trimmed.to_string(), None));
        }
        idx = abs_end;
    }

    out
}

fn find_balanced_paren_close(s: &str, start: usize) -> Option<usize> {
    let mut depth = 1usize;
    for (off, ch) in s[start..].char_indices() {
        if ch.is_whitespace() {
            return None;
        }
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(start + off);
                }
            }
            _ => {}
        }
    }
    None
}

fn trim_bare_url_trailing(raw: &str) -> &str {
    let mut s = raw;
    loop {
        let next = s.trim_end_matches(['.', ',', ';', ']', '!', '?']);
        if next.len() != s.len() {
            s = next;
            continue;
        }
        if let Some(stripped) = s.strip_suffix(')') {
            let opens = stripped.bytes().filter(|&b| b == b'(').count();
            let closes = stripped.bytes().filter(|&b| b == b')').count();
            if closes >= opens {
                s = stripped;
                continue;
            }
        }
        break;
    }
    s
}

fn strip_persisted_ref_suffix(line: &str) -> &str {
    split_persisted_ref(line.trim_end()).0
}

fn strip_urls_for_context(text: &str) -> String {
    let no_ref = strip_persisted_ref_suffix(text);
    let mut cleaned = extract_title(no_ref);
    for (url, label) in extract_urls(&cleaned) {
        if let Some(lbl) = label {
            let md = format!("[{lbl}]({url})");
            cleaned = cleaned.replace(&md, &lbl);
        } else {
            let empty_md = format!("[]({url})");
            cleaned = cleaned.replace(&empty_md, "");
        }
        cleaned = cleaned.replace(&url, "");
    }
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn collect_immediate_children_str(lines: &[&str], source_line: u32) -> Vec<String> {
    let idx = source_line.saturating_sub(1) as usize;
    if idx >= lines.len() {
        return Vec::new();
    }
    let base_indent = leading_spaces(lines[idx]);
    let mut children = Vec::new();
    for line in lines.iter().skip(idx + 1) {
        if line.trim().is_empty() {
            break;
        }
        let indent = leading_spaces(line);
        if indent <= base_indent {
            break;
        }
        if indent <= base_indent + 2 {
            children.push(line.trim().to_string());
            if children.len() >= 3 {
                break;
            }
        }
    }
    children
}

pub fn line_contains_unlinked_term(
    line: &str,
    term: &str,
    canonical_title: &str,
    aliases: &[String],
) -> bool {
    let cleaned = strip_inline_code(line);
    // Exclude lines that already link to this node or alias.
    let mut linked_targets = HashSet::new();
    for link in extract_links(&cleaned) {
        linked_targets.insert(normalize_node_key(&link.target));
    }
    if linked_targets.contains(&normalize_node_key(canonical_title)) {
        return false;
    }
    for alias in aliases {
        if linked_targets.contains(&normalize_node_key(alias)) {
            return false;
        }
    }

    // Also skip headings matching the note title itself.
    if cleaned.trim_start().starts_with('#') {
        return false;
    }

    find_whole_word_case_insensitive(&cleaned, term).is_some()
}

pub fn find_whole_word_case_insensitive(haystack: &str, needle: &str) -> Option<(usize, usize)> {
    let h_lower = haystack.to_ascii_lowercase();
    let n_lower = needle.trim().to_ascii_lowercase();
    if n_lower.is_empty() || h_lower.len() != haystack.len() {
        // Fallback for non-ASCII case changes: scan char indices safely.
        return find_whole_word_unicode(haystack, needle.trim());
    }

    let bytes = h_lower.as_bytes();
    let mut start = 0usize;
    while let Some(rel) = h_lower[start..].find(&n_lower) {
        let abs = start + rel;
        let end = abs + n_lower.len();
        let left_ok = abs == 0 || !is_word_byte(bytes[abs - 1]);
        let right_ok = end == bytes.len() || !is_word_byte(bytes[end]);
        if left_ok && right_ok {
            return Some((abs, end));
        }
        start = abs + 1;
    }
    None
}

fn find_whole_word_unicode(haystack: &str, needle: &str) -> Option<(usize, usize)> {
    let n_lower = needle.to_lowercase();
    for (idx, _) in haystack.char_indices() {
        let rest = &haystack[idx..];
        if rest.to_lowercase().starts_with(&n_lower) {
            let end = idx + needle.len();
            if haystack.is_char_boundary(end) {
                let left_ok = haystack[..idx]
                    .chars()
                    .next_back()
                    .is_none_or(|c| !c.is_alphanumeric() && c != '_');
                let right_ok = haystack[end..]
                    .chars()
                    .next()
                    .is_none_or(|c| !c.is_alphanumeric() && c != '_');
                if left_ok && right_ok {
                    return Some((idx, end));
                }
            }
        }
    }
    None
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

pub fn file_display_label(path: &Path) -> String {
    if let Some(date) = file_date(path) {
        return date.format("%Y-%m-%d").to_string();
    }
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("note")
        .to_string()
}

fn file_fingerprint(path: &Path) -> std::io::Result<(i64, i64, i64)> {
    let meta = fs::metadata(path)?;
    let size_bytes = meta.len().min(i64::MAX as u64) as i64;
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos().min(i64::MAX as u128) as i64)
        .unwrap_or(0);
    #[cfg(unix)]
    let ctime_ns = {
        use std::os::unix::fs::MetadataExt;
        meta.ctime()
            .saturating_mul(1_000_000_000)
            .saturating_add(meta.ctime_nsec())
    };
    #[cfg(not(unix))]
    let ctime_ns = 0;
    Ok((mtime_ns, ctime_ns, size_bytes))
}

fn is_corruption_error(err: &rusqlite::Error) -> bool {
    match err {
        rusqlite::Error::SqliteFailure(ffi, msg) => {
            if matches!(
                ffi.code,
                rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase
            ) {
                return true;
            }
            msg.as_deref().is_some_and(|m| {
                let lower = m.to_ascii_lowercase();
                lower.contains("corrupt")
                    || lower.contains("malformed")
                    || lower.contains("not a database")
            })
        }
        _ => false,
    }
}

fn escape_like_prefix(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            other => out.push(other),
        }
    }
    out
}

struct Store {
    conn: Connection,
}

impl Store {
    fn open(db_path: &Path) -> rusqlite::Result<Self> {
        if let Some(parent) = db_path.parent() {
            fs::create_dir_all(parent).ok();
        }
        let conn = Connection::open(db_path)?;
        let store = Self { conn };
        store.apply_pragmas()?;
        store.ensure_schema()?;
        Ok(store)
    }

    fn apply_pragmas(&self) -> rusqlite::Result<()> {
        self.conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 5000;
             PRAGMA cache_size = -64000;
             PRAGMA foreign_keys = ON;
             PRAGMA temp_store = MEMORY;",
        )?;
        Ok(())
    }

    fn ensure_schema(&self) -> rusqlite::Result<()> {
        let version: i32 = self
            .conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap_or(0);

        if version != SCHEMA_VERSION {
            let has_existing_tables: bool = if version != 0 {
                true
            } else {
                self.conn
                    .query_row(
                        "SELECT COUNT(*) FROM sqlite_master
                         WHERE type IN ('table', 'trigger')
                           AND name IN (
                             'documents', 'files', 'fm_scalar', 'edges', 'indexed_files',
                             'nodes', 'links', 'tasks', 'meetings', 'urls',
                             'documents_fts', 'files_fts',
                             'documents_ai', 'documents_ad', 'documents_au',
                             'files_ai', 'files_ad', 'files_au'
                           )",
                        [],
                        |row| row.get::<_, i64>(0),
                    )
                    .unwrap_or(0)
                    > 0
            };
            if has_existing_tables {
                // Derived index: drop legacy, incompatible, or partially rebuilt schema cleanly.
                self.conn.execute_batch(
                    "DROP TRIGGER IF EXISTS documents_ai;
                     DROP TRIGGER IF EXISTS documents_ad;
                     DROP TRIGGER IF EXISTS documents_au;
                     DROP TRIGGER IF EXISTS files_ai;
                     DROP TRIGGER IF EXISTS files_ad;
                     DROP TRIGGER IF EXISTS files_au;
                     DROP TABLE IF EXISTS documents_fts;
                     DROP TABLE IF EXISTS documents;
                     DROP TABLE IF EXISTS files_fts;
                     DROP TABLE IF EXISTS files;
                     DROP TABLE IF EXISTS fm_scalar;
                     DROP TABLE IF EXISTS edges;
                     DROP TABLE IF EXISTS indexed_files;
                     DROP TABLE IF EXISTS nodes;
                     DROP TABLE IF EXISTS links;
                     DROP TABLE IF EXISTS tasks;
                     DROP TABLE IF EXISTS meetings;
                     DROP TABLE IF EXISTS urls;",
                )?;
            }
            self.conn.execute_batch(SCHEMA_SQL)?;
            let _ = self.conn.execute(
                "INSERT INTO documents_fts(documents_fts, rank) VALUES('rank', 'bm25(10.0, 1.0)')",
                [],
            );
            self.conn
                .pragma_update(None, "user_version", SCHEMA_VERSION)?;
        } else {
            let has_ctime: i64 = self.conn.query_row(
                "SELECT COUNT(*) FROM pragma_table_info('indexed_files') WHERE name = 'ctime_ns'",
                [],
                |row| row.get(0),
            )?;
            if has_ctime == 0 {
                self.conn.execute(
                    "ALTER TABLE indexed_files ADD COLUMN ctime_ns INTEGER NOT NULL DEFAULT 0",
                    [],
                )?;
            }
            self.conn.execute(
                "CREATE INDEX IF NOT EXISTS idx_edges_dst_path ON edges(dst_path, kind)",
                [],
            )?;
            let trigger_count: i64 = self.conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master
                 WHERE type = 'trigger'
                   AND name IN ('documents_ai','documents_ad','documents_au','files_ai','files_ad','files_au')",
                [],
                |row| row.get(0),
            )?;
            if trigger_count != 6 {
                self.enable_triggers()?;
                self.rebuild_fts()?;
            }
        }
        Ok(())
    }

    fn indexed_file_meta(&self) -> rusqlite::Result<HashMap<String, (i64, i64, i64)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT path, mtime_ns, ctime_ns, size_bytes FROM indexed_files")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })?;
        let mut map = HashMap::new();
        for row in rows {
            let (path, mtime, ctime, size) = row?;
            map.insert(path, (mtime, ctime, size));
        }
        Ok(map)
    }

    fn delete_file_meta(&self, path: &str) -> rusqlite::Result<()> {
        self.conn
            .execute("DELETE FROM indexed_files WHERE path = ?1", params![path])?;
        Ok(())
    }

    fn delete_file_rows(&self, path: &str) -> rusqlite::Result<()> {
        delete_file_rows_conn(&self.conn, path)
    }

    fn prune_orphan_virtual_nodes(&self) -> rusqlite::Result<()> {
        self.conn.execute(
            "DELETE FROM nodes
             WHERE kind = 'virtual'
               AND NOT EXISTS (
                   SELECT 1 FROM links WHERE links.target_norm = nodes.norm_key
               )",
            [],
        )?;
        Ok(())
    }

    fn list_nodes(&self, query: &str, limit: u32) -> rusqlite::Result<Vec<NodeSummary>> {
        let q_norm = normalize_node_key(query);
        if q_norm.is_empty() {
            let mut stmt = self.conn.prepare(
                "SELECT n.norm_key, n.zettel_id, n.title, n.kind, n.path, n.aliases,
                        COALESCE(lc.bl_count, 0) AS bl_count
                 FROM nodes n
                 LEFT JOIN (
                     SELECT target_norm, COUNT(*) AS bl_count
                     FROM links
                     GROUP BY target_norm
                 ) lc ON lc.target_norm = n.norm_key
                 WHERE n.kind IN ('zettel', 'virtual')
                 ORDER BY bl_count DESC,
                          CASE n.kind WHEN 'zettel' THEN 0 WHEN 'virtual' THEN 1 ELSE 2 END,
                          n.title ASC
                 LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![limit], map_node_summary_row)?;
            return rows.collect();
        }

        let mut stmt = self.conn.prepare(
            "SELECT n.norm_key, n.zettel_id, n.title, n.kind, n.path, n.aliases,
                    COALESCE(lc.bl_count, 0) AS bl_count
             FROM nodes n
             LEFT JOIN (
                 SELECT target_norm, COUNT(*) AS bl_count
                 FROM links
                 GROUP BY target_norm
             ) lc ON lc.target_norm = n.norm_key
             WHERE n.kind IN ('zettel', 'virtual')
               AND (
                   INSTR(n.norm_key, ?1) > 0
                   OR (n.zettel_id IS NOT NULL AND INSTR(LOWER(n.zettel_id), ?1) > 0)
                   OR (n.aliases != '' AND INSTR(LOWER(n.aliases), ?1) > 0)
               )
             ORDER BY bl_count DESC,
                      CASE n.kind WHEN 'zettel' THEN 0 WHEN 'virtual' THEN 1 ELSE 2 END,
                      n.title ASC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![q_norm, limit], map_node_summary_row)?;
        rows.collect()
    }

    fn resolve_node(&self, target: &str) -> rusqlite::Result<Option<NodeSummary>> {
        let needle = normalize_node_key(unwrap_node_target(target));
        if needle.is_empty() {
            return Ok(None);
        }

        // 1. Exact non-virtual norm_key match
        if let Some(node) = self.query_single_node(
            "SELECT n.norm_key, n.zettel_id, n.title, n.kind, n.path, n.aliases,
                    (SELECT COUNT(*) FROM links l WHERE l.target_norm = n.norm_key) AS bl_count
             FROM nodes n
             WHERE n.kind != 'virtual' AND n.norm_key = ?1
             LIMIT 1",
            params![needle],
        )? {
            return Ok(Some(node));
        }

        // 2. Exact alias match
        {
            let mut stmt = self.conn.prepare(
                "SELECT n.norm_key, n.zettel_id, n.title, n.kind, n.path, n.aliases,
                        (SELECT COUNT(*) FROM links l WHERE l.target_norm = n.norm_key) AS bl_count
                 FROM nodes n
                 WHERE n.aliases != ''
                 ORDER BY CASE n.kind WHEN 'zettel' THEN 0 WHEN 'daily' THEN 1 ELSE 2 END, n.title ASC",
            )?;
            let rows = stmt.query_map([], map_node_summary_row)?;
            for row in rows {
                let node = row?;
                if node.aliases.iter().any(|a| normalize_node_key(a) == needle) {
                    return Ok(Some(node));
                }
            }
        }

        // 3. Exact virtual norm_key match
        if let Some(node) = self.query_single_node(
            "SELECT n.norm_key, n.zettel_id, n.title, n.kind, n.path, n.aliases,
                    (SELECT COUNT(*) FROM links l WHERE l.target_norm = n.norm_key) AS bl_count
             FROM nodes n
             WHERE n.kind = 'virtual' AND n.norm_key = ?1
             LIMIT 1",
            params![needle],
        )? {
            return Ok(Some(node));
        }

        // 4. Exact zettel_id match
        if let Some(node) = self.query_single_node(
            "SELECT n.norm_key, n.zettel_id, n.title, n.kind, n.path, n.aliases,
                    (SELECT COUNT(*) FROM links l WHERE l.target_norm = n.norm_key) AS bl_count
             FROM nodes n
             WHERE n.zettel_id = ?1
             LIMIT 1",
            params![needle],
        )? {
            return Ok(Some(node));
        }

        // 5. Filename stem match
        {
            let mut stmt = self.conn.prepare(
                "SELECT n.norm_key, n.zettel_id, n.title, n.kind, n.path, n.aliases,
                        (SELECT COUNT(*) FROM links l WHERE l.target_norm = n.norm_key) AS bl_count
                 FROM nodes n
                 WHERE n.path IS NOT NULL
                 ORDER BY CASE n.kind WHEN 'zettel' THEN 0 WHEN 'daily' THEN 1 ELSE 2 END, n.title ASC",
            )?;
            let rows = stmt.query_map([], map_node_summary_row)?;
            for row in rows {
                let node = row?;
                if node
                    .path
                    .as_ref()
                    .and_then(|p| p.file_stem())
                    .and_then(|s| s.to_str())
                    .is_some_and(|stem| stem.eq_ignore_ascii_case(&needle))
                {
                    return Ok(Some(node));
                }
            }
        }

        Ok(None)
    }

    fn query_single_node<P: rusqlite::Params>(
        &self,
        sql: &str,
        params: P,
    ) -> rusqlite::Result<Option<NodeSummary>> {
        let mut stmt = self.conn.prepare(sql)?;
        let mut rows = stmt.query_map(params, map_node_summary_row)?;
        rows.next().transpose()
    }

    fn list_tasks(
        &self,
        include_done: bool,
        days: Option<u32>,
    ) -> rusqlite::Result<Vec<IndexedTask>> {
        let mut sql = String::from(
            "SELECT path, line, done, priority, text, ref_id, file_date, due_date
             FROM tasks
             WHERE 1 = 1",
        );
        let mut params_vec: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
        if !include_done {
            sql.push_str(" AND done = 0");
        }
        if let Some(d) = days.filter(|&d| d != u32::MAX) {
            let today = chrono::Local::now().date_naive();
            if let Some(cutoff) = today.checked_sub_signed(chrono::Duration::days(i64::from(d))) {
                sql.push_str(" AND (file_date IS NULL OR file_date >= ?)");
                params_vec.push(Box::new(cutoff.format("%Y-%m-%d").to_string()));
            }
        }
        sql.push_str(" ORDER BY COALESCE(priority, 4) ASC, COALESCE(file_date, '') DESC, line ASC");

        let params_refs: Vec<&dyn rusqlite::types::ToSql> =
            params_vec.iter().map(|p| p.as_ref()).collect();
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_refs.as_slice(), |row| {
            let path: String = row.get(0)?;
            let done: i64 = row.get(2)?;
            let priority: Option<i64> = row.get(3)?;
            Ok(IndexedTask {
                path: PathBuf::from(path),
                line: row.get(1)?,
                done: done != 0,
                priority: priority.map(|p| p as u8),
                text: row.get(4)?,
                ref_id: row.get(5)?,
                file_date: row.get(6)?,
                due_date: row.get(7)?,
            })
        })?;
        rows.collect()
    }

    fn list_meetings(&self) -> rusqlite::Result<Vec<IndexedMeeting>> {
        let mut stmt = self.conn.prepare(
            "SELECT path, line_start, line_end, docid, title, raw_title, norm_title,
                    date, time_label, prep_line, notes_line, prep_count, notes_count, ended
             FROM meetings
             ORDER BY date DESC, COALESCE(time_label, '') ASC, line_start ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let path: String = row.get(0)?;
            let ended: i64 = row.get(13)?;
            Ok(IndexedMeeting {
                path: PathBuf::from(path),
                line_start: row.get(1)?,
                line_end: row.get(2)?,
                docid: row.get(3)?,
                title: row.get(4)?,
                raw_title: row.get(5)?,
                norm_title: row.get(6)?,
                date: row.get(7)?,
                time_label: row.get(8)?,
                prep_line: row.get(9)?,
                notes_line: row.get(10)?,
                prep_count: row.get(11)?,
                notes_count: row.get(12)?,
                ended: ended != 0,
            })
        })?;
        rows.collect()
    }

    fn list_urls(&self, query: &str, limit: u32) -> rusqlite::Result<Vec<IndexedUrl>> {
        let tokens: Vec<String> = query
            .split_whitespace()
            .map(|s| s.to_ascii_lowercase())
            .collect();
        let mut sql = String::from(
            "SELECT docid, path, line, url, label, context, created_at
             FROM urls
             WHERE 1 = 1",
        );
        let mut params_vec: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
        for tok in tokens {
            sql.push_str(
                " AND INSTR(LOWER(url || ' ' || COALESCE(label, '') || ' ' || context || ' ' || path), ?) > 0",
            );
            params_vec.push(Box::new(tok));
        }
        sql.push_str(" ORDER BY created_at DESC, path DESC, line ASC LIMIT ?");
        params_vec.push(Box::new(limit));

        let params_refs: Vec<&dyn rusqlite::types::ToSql> =
            params_vec.iter().map(|p| p.as_ref()).collect();
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_refs.as_slice(), |row| {
            let path: String = row.get(1)?;
            Ok(IndexedUrl {
                docid: row.get(0)?,
                path: PathBuf::from(path),
                line: row.get(2)?,
                url: row.get(3)?,
                label: row.get(4)?,
                context: row.get(5)?,
                created_at: row.get(6)?,
            })
        })?;
        rows.collect()
    }

    fn linked_references(
        &self,
        title: &str,
        aliases: &[String],
    ) -> rusqlite::Result<Vec<BacklinkHit>> {
        let mut keys = vec![normalize_node_key(title)];
        for alias in aliases {
            let k = normalize_node_key(alias);
            if !k.is_empty() && !keys.contains(&k) {
                keys.push(k);
            }
        }

        let placeholders: Vec<String> = (1..=keys.len()).map(|i| format!("?{i}")).collect();
        let sql = format!(
            "SELECT source_docid, source_path, source_line, source_text, parent_text, child_text
             FROM links
             WHERE target_norm IN ({})
             ORDER BY source_path DESC, source_line ASC",
            placeholders.join(", ")
        );
        let params_refs: Vec<&dyn rusqlite::types::ToSql> = keys
            .iter()
            .map(|k| k as &dyn rusqlite::types::ToSql)
            .collect();

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_refs.as_slice(), |row| {
            let path_str: String = row.get(1)?;
            let path = PathBuf::from(path_str);
            let child_raw: String = row.get(5)?;
            let child_lines = if child_raw.is_empty() {
                Vec::new()
            } else {
                child_raw.lines().map(str::to_string).collect()
            };
            Ok(BacklinkHit {
                source_docid: row.get(0)?,
                source_label: file_display_label(&path),
                source_path: path,
                source_line: row.get(2)?,
                line_text: row.get(3)?,
                parent_text: row.get(4)?,
                child_lines,
            })
        })?;

        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for row in rows {
            let hit = row?;
            if seen.insert((hit.source_path.clone(), hit.source_line)) {
                out.push(hit);
            }
        }
        Ok(out)
    }

    fn search_fts(
        &self,
        query: &str,
        limit: u32,
        from: Option<&str>,
        to: Option<&str>,
    ) -> rusqlite::Result<Vec<FindHit>> {
        let fts_query = sanitize_fts_query(query);
        let mut sql = String::from(
            "SELECT d.docid, d.path, d.title, d.body, d.line_start, d.line_end, d.created_at, rank
             FROM documents_fts
             JOIN documents d ON d.id = documents_fts.rowid
             WHERE documents_fts MATCH ?1 AND d.active = 1",
        );
        let mut params_vec: Vec<Box<dyn rusqlite::types::ToSql>> = vec![Box::new(fts_query)];

        if let Some(f) = from {
            sql.push_str(" AND d.created_at >= ?");
            params_vec.push(Box::new(f.to_string()));
        }
        if let Some(t) = to {
            sql.push_str(" AND d.created_at <= ?");
            params_vec.push(Box::new(format!("{t}T23:59:59.999Z")));
        }

        sql.push_str(" ORDER BY rank LIMIT ?");
        params_vec.push(Box::new(limit));

        let params_refs: Vec<&dyn rusqlite::types::ToSql> =
            params_vec.iter().map(|p| p.as_ref()).collect();

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_refs.as_slice(), |row| {
            let path: String = row.get(1)?;
            Ok(FindHit {
                docid: row.get(0)?,
                path: PathBuf::from(path),
                title: row.get(2)?,
                body: row.get(3)?,
                line_start: row.get(4)?,
                line_end: row.get(5)?,
                created_at: row.get(6)?,
                score: row.get(7)?,
            })
        })?;

        let mut docs: Vec<FindHit> = rows.filter_map(|r| r.ok()).collect();
        apply_frecency(&mut docs);
        docs.sort_by(|a, b| {
            a.score
                .partial_cmp(&b.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        Ok(docs)
    }

    fn get_by_docid(&self, docid: &str) -> rusqlite::Result<Option<FindHit>> {
        let id = docid.trim_start_matches('#');
        let mut stmt = self.conn.prepare(
            "SELECT docid, path, title, body, line_start, line_end, created_at
             FROM documents WHERE docid = ?1 AND active = 1 LIMIT 1",
        )?;
        let mut rows = stmt.query([id])?;
        if let Some(row) = rows.next()? {
            let path: String = row.get(1)?;
            return Ok(Some(FindHit {
                docid: row.get(0)?,
                path: PathBuf::from(path),
                title: row.get(2)?,
                body: row.get(3)?,
                line_start: row.get(4)?,
                line_end: row.get(5)?,
                created_at: row.get(6)?,
                score: 0.0,
            }));
        }
        Ok(None)
    }

    fn recent(&self, limit: u32, days: u32) -> rusqlite::Result<Vec<FindHit>> {
        let now = chrono::Local::now();
        let cutoff = now - chrono::Duration::days(days as i64);
        let cutoff_str = cutoff.to_rfc3339();
        let max_str = format!("{}T23:59:59.999Z", now.format("%Y-%m-%d"));
        let mut stmt = self.conn.prepare(
            "SELECT docid, path, title, body, line_start, line_end, created_at
             FROM documents WHERE active = 1 AND created_at >= ?1 AND created_at <= ?2
             ORDER BY created_at DESC, line_start DESC LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![cutoff_str, max_str, limit], |row| {
            let path: String = row.get(1)?;
            Ok(FindHit {
                docid: row.get(0)?,
                path: PathBuf::from(path),
                title: row.get(2)?,
                body: row.get(3)?,
                line_start: row.get(4)?,
                line_end: row.get(5)?,
                created_at: row.get(6)?,
                score: 0.0,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    fn count(&self) -> rusqlite::Result<u32> {
        let n: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM documents WHERE active = 1", [], |r| {
                    r.get(0)
                })?;
        Ok(n as u32)
    }

    fn disable_triggers(&self) -> rusqlite::Result<()> {
        self.conn.execute_batch(
            "DROP TRIGGER IF EXISTS documents_ai;
             DROP TRIGGER IF EXISTS documents_ad;
             DROP TRIGGER IF EXISTS documents_au;
             DROP TRIGGER IF EXISTS files_ai;
             DROP TRIGGER IF EXISTS files_ad;
             DROP TRIGGER IF EXISTS files_au;",
        )?;
        Ok(())
    }

    fn enable_triggers(&self) -> rusqlite::Result<()> {
        self.conn.execute_batch(
            "CREATE TRIGGER IF NOT EXISTS documents_ai AFTER INSERT ON documents BEGIN
               INSERT INTO documents_fts(rowid, title, body) VALUES (new.id, new.title, new.body);
             END;
             CREATE TRIGGER IF NOT EXISTS documents_ad AFTER DELETE ON documents BEGIN
               INSERT INTO documents_fts(documents_fts, rowid, title, body)
                 VALUES('delete', old.id, old.title, old.body);
             END;
             CREATE TRIGGER IF NOT EXISTS documents_au AFTER UPDATE ON documents BEGIN
               INSERT INTO documents_fts(documents_fts, rowid, title, body)
                 VALUES('delete', old.id, old.title, old.body);
               INSERT INTO documents_fts(rowid, title, body) VALUES (new.id, new.title, new.body);
             END;
             CREATE TRIGGER IF NOT EXISTS files_ai AFTER INSERT ON files BEGIN
               INSERT INTO files_fts(rowid, title, body, fm_text)
                 VALUES (new.rowid, new.title, new.body, new.fm_text);
             END;
             CREATE TRIGGER IF NOT EXISTS files_ad AFTER DELETE ON files BEGIN
               INSERT INTO files_fts(files_fts, rowid, title, body, fm_text)
                 VALUES('delete', old.rowid, old.title, old.body, old.fm_text);
             END;
             CREATE TRIGGER IF NOT EXISTS files_au AFTER UPDATE ON files BEGIN
               INSERT INTO files_fts(files_fts, rowid, title, body, fm_text)
                 VALUES('delete', old.rowid, old.title, old.body, old.fm_text);
               INSERT INTO files_fts(rowid, title, body, fm_text)
                 VALUES (new.rowid, new.title, new.body, new.fm_text);
             END;",
        )?;
        Ok(())
    }

    fn rebuild_fts(&self) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO documents_fts(documents_fts) VALUES('rebuild')",
            [],
        )?;
        self.conn.execute(
            "INSERT INTO files_fts(files_fts) VALUES('rebuild')",
            [],
        )?;
        Ok(())
    }
}

fn insert_entry_conn(conn: &Connection, entry: &Entry) -> rusqlite::Result<i64> {
    conn.execute(
        "INSERT INTO documents (docid, path, title, body, line_start, line_end, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            entry.docid,
            entry.path.to_string_lossy().to_string(),
            entry.title,
            entry.body,
            entry.line_start,
            entry.line_end,
            entry.created_at,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

fn delete_file_rows_conn(conn: &Connection, path: &str) -> rusqlite::Result<()> {
    let rel_path: Option<String> = conn
        .query_row(
            "SELECT rel_path FROM files WHERE path = ?1 LIMIT 1",
            params![path],
            |row| row.get(0),
        )
        .ok();
    if let Some(rel) = rel_path {
        conn.execute("DELETE FROM fm_scalar WHERE path = ?1", params![rel])?;
        conn.execute("DELETE FROM edges WHERE src_path = ?1", params![rel])?;
        conn.execute("DELETE FROM files WHERE rel_path = ?1", params![rel])?;
    }
    conn.execute("DELETE FROM documents WHERE path = ?1", params![path])?;
    conn.execute("DELETE FROM links WHERE source_path = ?1", params![path])?;
    conn.execute("DELETE FROM nodes WHERE path = ?1", params![path])?;
    conn.execute("DELETE FROM tasks WHERE path = ?1", params![path])?;
    conn.execute("DELETE FROM meetings WHERE path = ?1", params![path])?;
    conn.execute("DELETE FROM urls WHERE path = ?1", params![path])?;
    Ok(())
}

fn resolve_file_rel_conn(conn: &Connection, target: &str) -> rusqlite::Result<Option<String>> {
    if let Ok(rel) = conn.query_row(
        "SELECT rel_path FROM files WHERE rel_path = ?1 OR stable_id = ?1 OR path = ?1 LIMIT 1",
        params![target],
        |row| row.get::<_, String>(0),
    ) {
        return Ok(Some(rel));
    }
    let norm = normalize_node_key(unwrap_node_target(target));
    if norm.is_empty() {
        return Ok(None);
    }
    Ok(conn
        .query_row(
            "SELECT f.rel_path
             FROM nodes n
             JOIN files f ON f.path = n.path
             WHERE n.kind != 'virtual' AND n.norm_key = ?1
             LIMIT 1",
            params![norm],
            |row| row.get::<_, String>(0),
        )
        .ok())
}

fn resolve_edge_destinations_conn(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE edges
         SET dst_path = COALESCE(
             (SELECT f.rel_path FROM files f WHERE f.rel_path = edges.dst ORDER BY f.rel_path ASC LIMIT 1),
             (SELECT f.rel_path FROM files f WHERE f.stable_id = edges.dst ORDER BY f.rel_path ASC LIMIT 1),
             (SELECT f.rel_path FROM files f WHERE LOWER(f.stable_id) = edges.dst ORDER BY f.rel_path ASC LIMIT 1),
             (SELECT f.rel_path
              FROM nodes n
              JOIN files f ON f.path = n.path
              WHERE n.kind != 'virtual' AND n.norm_key = edges.dst
              ORDER BY f.rel_path ASC
              LIMIT 1)
         )",
        [],
    )?;
    Ok(())
}

fn map_node_summary_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<NodeSummary> {
    let path: Option<String> = row.get(4)?;
    let aliases_raw: String = row.get(5)?;
    let aliases = aliases_raw
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect::<Vec<_>>();
    let count: i64 = row.get(6)?;
    Ok(NodeSummary {
        norm_key: row.get(0)?,
        zettel_id: row.get(1)?,
        title: row.get(2)?,
        kind: NodeKind::from_str(&row.get::<_, String>(3)?),
        path: path.map(PathBuf::from),
        aliases,
        backlink_count: count.max(0) as u32,
    })
}

pub fn sanitize_fts_query(input: &str) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return "\"\"".to_string();
    }

    if trimmed.to_uppercase().contains(" OR ") {
        let parts: Vec<String> = trimmed
            .split_whitespace()
            .filter(|p| !p.eq_ignore_ascii_case("OR"))
            .map(format_fts_term)
            .collect();
        return parts.join(" OR ");
    }

    if trimmed.contains(" -") {
        let mut tokens: Vec<&str> = trimmed.split_whitespace().collect();
        let mut out = Vec::new();
        while let Some(tok) = tokens.first().copied() {
            tokens.remove(0);
            if tok.starts_with('-') && tok.len() > 1 {
                let neg = tok[1..].replace('"', "\"\"");
                out.push(format!("NOT \"{neg}\""));
            } else {
                out.push(format_fts_term(tok));
            }
        }
        return out.join(" AND ");
    }

    format_fts_term(trimmed)
}

fn format_fts_term(raw: &str) -> String {
    let escaped = raw.replace('"', "\"\"");
    if raw.chars().last().is_some_and(|c| c.is_alphanumeric()) {
        format!("(\"{escaped}\" OR \"{escaped}\"*)")
    } else {
        format!("\"{escaped}\"")
    }
}

fn apply_frecency(docs: &mut [FindHit]) {
    let now = chrono::Local::now();
    for doc in docs.iter_mut() {
        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(&doc.created_at) {
            let age_days = (now.with_timezone(&chrono::Utc) - dt.with_timezone(&chrono::Utc))
                .num_days()
                .max(0) as f64;
            if age_days <= 7.0 {
                let boost = 1.0 + (7.0 - age_days) * 0.05;
                doc.score *= boost;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_phrase() {
        assert_eq!(
            sanitize_fts_query("hello world"),
            "(\"hello world\" OR \"hello world\"*)"
        );
        assert_eq!(sanitize_fts_query("foo/"), "\"foo/\"");
    }

    #[test]
    fn sanitize_or() {
        assert_eq!(
            sanitize_fts_query("standup OR kubernetes"),
            "(\"standup\" OR \"standup\"*) OR (\"kubernetes\" OR \"kubernetes\"*)"
        );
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
