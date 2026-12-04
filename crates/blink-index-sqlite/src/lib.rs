use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use blink_core::markdown::{
    extract_links, file_date, is_zettel_content, leading_spaces, normalize_node_key,
    note_stem_title, parse_blocks, parse_entries, parse_frontmatter, strip_inline_code,
    unwrap_node_target,
};
use blink_core::{
    CoreError, DerivedIndex, FindHit, FindPort, FindQuery, FindScope, LinkKind, ReadPort,
    ReadRequest,
};
use rusqlite::{params, Connection};

pub const SCHEMA_VERSION: i32 = 6;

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

CREATE TABLE IF NOT EXISTS indexed_files (
  path TEXT PRIMARY KEY,
  mtime_ns INTEGER NOT NULL,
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

CREATE TABLE IF NOT EXISTS links (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  source_docid TEXT NOT NULL,
  source_path TEXT NOT NULL,
  source_line INTEGER NOT NULL,
  source_text TEXT NOT NULL,
  parent_text TEXT NOT NULL DEFAULT '',
  target_norm TEXT NOT NULL,
  target_raw TEXT NOT NULL,
  kind TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_links_target ON links(target_norm);
CREATE INDEX IF NOT EXISTS idx_links_source_path ON links(source_path);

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

/// Derived SQLite FTS5 + knowledge-graph index built purely from Markdown files via [`ReadPort`].
///
/// The database at `db_path` is strictly disposable and non-authoritative: deleting or
/// corrupting it triggers a clean rebuild from Markdown.
#[derive(Debug, Clone)]
pub struct SqliteIndex {
    db_path: PathBuf,
}

impl SqliteIndex {
    pub fn new(db_path: PathBuf) -> Self {
        Self { db_path }
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    /// Incrementally synchronize `index.sqlite` with the Markdown files on disk.
    ///
    /// If the index file is missing or corrupt, performs a full [`DerivedIndex::rebuild`].
    pub fn sync(&self, reader: &dyn ReadPort) -> Result<SyncReport, IndexError> {
        let (_, report) = self.open_synced(reader)?;
        Ok(report)
    }

    fn open_synced(&self, reader: &dyn ReadPort) -> Result<(Store, SyncReport), IndexError> {
        if !self.db_path.exists() {
            self.rebuild(reader)?;
            let store = Store::open(&self.db_path)?;
            return Ok((
                store,
                SyncReport {
                    files_reindexed: 0,
                    files_removed: 0,
                    rebuilt: true,
                },
            ));
        }

        let store = match Store::open(&self.db_path) {
            Ok(store) => store,
            Err(_) => {
                self.rebuild(reader)?;
                let store = Store::open(&self.db_path)?;
                return Ok((
                    store,
                    SyncReport {
                        files_reindexed: 0,
                        files_removed: 0,
                        rebuilt: true,
                    },
                ));
            }
        };

        let existing = match store.indexed_file_meta() {
            Ok(map) => map,
            Err(_) => {
                drop(store);
                self.rebuild(reader)?;
                let store = Store::open(&self.db_path)?;
                return Ok((
                    store,
                    SyncReport {
                        files_reindexed: 0,
                        files_removed: 0,
                        rebuilt: true,
                    },
                ));
            }
        };

        let disk_files = reader.list_files(None)?;
        let mut disk_map: HashMap<String, (PathBuf, i64, i64)> =
            HashMap::with_capacity(disk_files.len());
        for path in disk_files {
            if let Ok((mtime_ns, size_bytes)) = file_fingerprint(&path) {
                disk_map.insert(
                    path.to_string_lossy().to_string(),
                    (path, mtime_ns, size_bytes),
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

        for (path_str, (path, mtime_ns, size_bytes)) in &disk_map {
            let needs_update = existing
                .get(path_str)
                .is_none_or(|&(old_m, old_s)| old_m != *mtime_ns || old_s != *size_bytes);
            if needs_update {
                index_single_file(&store, reader, path, *mtime_ns, *size_bytes)?;
                report.files_reindexed += 1;
            }
        }

        if report.files_removed > 0 || report.files_reindexed > 0 {
            store.prune_orphan_virtual_nodes()?;
        }

        Ok((store, report))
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
        let (store, _) = self.open_synced(reader)?;
        Ok(store.search_fts(query, limit, None, None)?)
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
        let (store, _) = self.open_synced(reader)?;
        Ok(store.recent(limit, days)?)
    }

    pub fn get_by_docid(
        &self,
        reader: &dyn ReadPort,
        docid: &str,
    ) -> Result<Option<FindHit>, IndexError> {
        let (store, _) = self.open_synced(reader)?;
        Ok(store.get_by_docid(docid)?)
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
        let (store, _) = self.open_synced(reader)?;
        Ok(store.list_nodes(query, limit)?)
    }

    pub fn resolve_node(
        &self,
        reader: &dyn ReadPort,
        target: &str,
    ) -> Result<Option<NodeSummary>, IndexError> {
        let (store, _) = self.open_synced(reader)?;
        Ok(store.resolve_node(target)?)
    }

    pub fn linked_references(
        &self,
        reader: &dyn ReadPort,
        title: &str,
        aliases: &[String],
    ) -> Result<Vec<BacklinkHit>, IndexError> {
        let (store, _) = self.open_synced(reader)?;
        let rows = store.linked_references(title, aliases)?;
        let mut cache: HashMap<PathBuf, Vec<String>> = HashMap::new();
        let mut hits = Vec::with_capacity(rows.len());

        for mut hit in rows {
            let lines = cache.entry(hit.source_path.clone()).or_insert_with(|| {
                reader
                    .read(&ReadRequest::file(&hit.source_path))
                    .map(|r| r.body.lines().map(str::to_string).collect())
                    .unwrap_or_default()
            });
            hit.child_lines = collect_immediate_children(lines, hit.source_line);
            hits.push(hit);
        }

        Ok(hits)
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

        let (store, _) = self.open_synced(reader)?;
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
                let content = match reader.read(&ReadRequest::file(&doc.path)) {
                    Ok(r) => r.body,
                    Err(_) => continue,
                };
                let mut in_fence = false;
                let lines: Vec<&str> = content.lines().collect();
                let start_idx = doc.line_start.saturating_sub(1) as usize;
                let end_idx = (doc.line_end as usize).min(lines.len());
                for (idx, line) in lines.iter().enumerate().take(end_idx).skip(start_idx) {
                    if line.trim_start().starts_with("```") {
                        in_fence = !in_fence;
                        continue;
                    }
                    if in_fence {
                        continue;
                    }
                    let line_no = (idx + 1) as u32;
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

    fn remove_db_files(&self) {
        let _ = fs::remove_file(&self.db_path);
        let wal = PathBuf::from(format!("{}-wal", self.db_path.display()));
        let shm = PathBuf::from(format!("{}-shm", self.db_path.display()));
        let _ = fs::remove_file(wal);
        let _ = fs::remove_file(shm);
    }
}

impl DerivedIndex for SqliteIndex {
    type Error = IndexError;

    fn rebuild(&self, reader: &dyn ReadPort) -> Result<u32, Self::Error> {
        self.remove_db_files();
        let mut store = Store::open(&self.db_path)?;
        let files = reader.list_files(None)?;

        store.disable_triggers()?;
        let tx = store.conn.transaction()?;
        tx.execute("DELETE FROM documents", [])?;
        tx.execute("DELETE FROM indexed_files", [])?;
        tx.execute("DELETE FROM nodes", [])?;
        tx.execute("DELETE FROM links", [])?;

        let mut total = 0u32;
        for file in files {
            let content = reader.read(&ReadRequest::file(&file))?.body;
            let entries = parse_entries(&content, &file);
            let path_str = file.to_string_lossy().to_string();
            let (mtime_ns, size_bytes) = file_fingerprint(&file)?;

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

            index_file_graph_tx(&tx, &file, &path_str, &content)?;

            tx.execute(
                "INSERT OR REPLACE INTO indexed_files (path, mtime_ns, size_bytes)
                 VALUES (?1, ?2, ?3)",
                params![path_str, mtime_ns, size_bytes],
            )?;
        }

        tx.commit()?;
        store.enable_triggers()?;
        store.rebuild_fts()?;
        Ok(total)
    }

    fn refresh_file(&self, reader: &dyn ReadPort, path: &Path) -> Result<u32, Self::Error> {
        let store = match Store::open(&self.db_path) {
            Ok(store) => store,
            Err(_) => {
                return self.rebuild(reader);
            }
        };

        let path_str = path.to_string_lossy().to_string();
        if !path.exists() {
            store.delete_file_rows(&path_str)?;
            store.delete_file_meta(&path_str)?;
            store.prune_orphan_virtual_nodes()?;
            return Ok(0);
        }

        let (mtime_ns, size_bytes) = file_fingerprint(path)?;
        let n = index_single_file(&store, reader, path, mtime_ns, size_bytes)?;
        store.prune_orphan_virtual_nodes()?;
        Ok(n)
    }

    fn is_available(&self) -> bool {
        self.db_path.exists()
    }

    fn entry_count(&self) -> Result<u32, Self::Error> {
        if !self.db_path.exists() {
            return Ok(0);
        }
        let store = Store::open(&self.db_path)?;
        Ok(store.count()?)
    }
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
    size_bytes: i64,
) -> Result<u32, IndexError> {
    let path_str = path.to_string_lossy().to_string();
    store.delete_file_rows(&path_str)?;
    let content = reader.read(&ReadRequest::file(path))?.body;
    let entries = parse_entries(&content, path);
    let mut total = 0u32;
    for entry in &entries {
        store.insert_entry(entry)?;
        total += 1;
    }
    index_file_graph_conn(&store.conn, path, &path_str, &content)?;
    store.upsert_file_meta(&path_str, mtime_ns, size_bytes)?;
    Ok(total)
}

fn index_file_graph_tx(
    tx: &rusqlite::Transaction<'_>,
    path: &Path,
    path_str: &str,
    content: &str,
) -> rusqlite::Result<()> {
    index_file_graph_conn(tx, path, path_str, content)
}

fn index_file_graph_conn(
    conn: &Connection,
    path: &Path,
    path_str: &str,
    content: &str,
) -> rusqlite::Result<()> {
    if is_zettel_content(content, path) {
        let (fm, _) = parse_frontmatter(content);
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
            let entries = parse_entries(content, path);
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
        for link in extract_links(&block.text) {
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
                "INSERT INTO links (source_docid, source_path, source_line, source_text, parent_text, target_norm, target_raw, kind)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    block.docid,
                    path_str,
                    block.line,
                    block.text,
                    parent_text,
                    target_norm,
                    link.target,
                    kind_str,
                ],
            )?;

            conn.execute(
                "INSERT OR IGNORE INTO nodes (norm_key, zettel_id, title, kind, path, aliases)
                 VALUES (?1, NULL, ?2, ?3, NULL, '')",
                params![target_norm, link.target, NodeKind::Virtual.as_str()],
            )?;
        }
    }

    Ok(())
}

fn collect_immediate_children(lines: &[String], source_line: u32) -> Vec<String> {
    let idx = source_line.saturating_sub(1) as usize;
    if idx >= lines.len() {
        return Vec::new();
    }
    let base_indent = leading_spaces(&lines[idx]);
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

fn file_fingerprint(path: &Path) -> std::io::Result<(i64, i64)> {
    let meta = fs::metadata(path)?;
    let size_bytes = meta.len().min(i64::MAX as u64) as i64;
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos().min(i64::MAX as u128) as i64)
        .unwrap_or(0);
    Ok((mtime_ns, size_bytes))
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
             PRAGMA busy_timeout = 500;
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
            if version != 0 {
                // Derived index: drop legacy/incompatible schema cleanly.
                self.conn.execute_batch(
                    "DROP TRIGGER IF EXISTS documents_ai;
                     DROP TRIGGER IF EXISTS documents_ad;
                     DROP TRIGGER IF EXISTS documents_au;
                     DROP TABLE IF EXISTS documents_fts;
                     DROP TABLE IF EXISTS documents;
                     DROP TABLE IF EXISTS indexed_files;
                     DROP TABLE IF EXISTS nodes;
                     DROP TABLE IF EXISTS links;",
                )?;
            }
            self.conn.execute_batch(SCHEMA_SQL)?;
            let _ = self.conn.execute(
                "INSERT INTO documents_fts(documents_fts, rank) VALUES('rank', 'bm25(10.0, 1.0)')",
                [],
            );
            self.conn
                .pragma_update(None, "user_version", SCHEMA_VERSION)?;
        }
        Ok(())
    }

    fn insert_entry(&self, entry: &blink_core::Entry) -> rusqlite::Result<i64> {
        self.conn.execute(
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
        Ok(self.conn.last_insert_rowid())
    }

    fn indexed_file_meta(&self) -> rusqlite::Result<HashMap<String, (i64, i64)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT path, mtime_ns, size_bytes FROM indexed_files")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?;
        let mut map = HashMap::new();
        for row in rows {
            let (path, mtime, size) = row?;
            map.insert(path, (mtime, size));
        }
        Ok(map)
    }

    fn upsert_file_meta(
        &self,
        path: &str,
        mtime_ns: i64,
        size_bytes: i64,
    ) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO indexed_files (path, mtime_ns, size_bytes)
             VALUES (?1, ?2, ?3)",
            params![path, mtime_ns, size_bytes],
        )?;
        Ok(())
    }

    fn delete_file_meta(&self, path: &str) -> rusqlite::Result<()> {
        self.conn
            .execute("DELETE FROM indexed_files WHERE path = ?1", params![path])?;
        Ok(())
    }

    fn delete_file_rows(&self, path: &str) -> rusqlite::Result<()> {
        self.conn
            .execute("DELETE FROM documents WHERE path = ?1", params![path])?;
        self.conn
            .execute("DELETE FROM links WHERE source_path = ?1", params![path])?;
        self.conn
            .execute("DELETE FROM nodes WHERE path = ?1", params![path])?;
        Ok(())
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
        let mut stmt = self.conn.prepare(
            "SELECT n.norm_key, n.zettel_id, n.title, n.kind, n.path, n.aliases,
                    (SELECT COUNT(*) FROM links l WHERE l.target_norm = n.norm_key) AS bl_count
             FROM nodes n
             WHERE n.kind IN ('zettel', 'virtual')
             ORDER BY bl_count DESC,
                      CASE n.kind WHEN 'zettel' THEN 0 WHEN 'virtual' THEN 1 ELSE 2 END,
                      n.title ASC",
        )?;

        let rows = stmt.query_map([], |row| {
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
        })?;

        let mut all = Vec::new();
        for row in rows {
            let node = row?;
            if q_norm.is_empty()
                || node.norm_key.contains(&q_norm)
                || node
                    .zettel_id
                    .as_deref()
                    .is_some_and(|id| id.contains(&q_norm))
                || node
                    .aliases
                    .iter()
                    .any(|a| normalize_node_key(a).contains(&q_norm))
            {
                all.push(node);
                if all.len() >= limit as usize {
                    break;
                }
            }
        }
        Ok(all)
    }

    fn resolve_node(&self, target: &str) -> rusqlite::Result<Option<NodeSummary>> {
        let needle = normalize_node_key(unwrap_node_target(target));
        if needle.is_empty() {
            return Ok(None);
        }

        let nodes = self.list_nodes("", 10_000)?;
        // 1. Exact real-page title match (Zettel / Daily before Virtual so [[alias]] links cannot shadow a page alias)
        if let Some(n) = nodes
            .iter()
            .find(|n| n.kind != NodeKind::Virtual && n.norm_key == needle)
        {
            return Ok(Some(n.clone()));
        }
        // 2. Exact alias match
        if let Some(n) = nodes
            .iter()
            .find(|n| n.aliases.iter().any(|a| normalize_node_key(a) == needle))
        {
            return Ok(Some(n.clone()));
        }
        // 3. Exact virtual node title match
        if let Some(n) = nodes.iter().find(|n| n.norm_key == needle) {
            return Ok(Some(n.clone()));
        }
        // 3. Exact Zettel ID match
        if let Some(n) = nodes
            .iter()
            .find(|n| n.zettel_id.as_deref().is_some_and(|id| id == needle))
        {
            return Ok(Some(n.clone()));
        }
        // 4. Filename stem match
        if let Some(n) = nodes.iter().find(|n| {
            n.path
                .as_ref()
                .and_then(|p| p.file_stem())
                .and_then(|s| s.to_str())
                .is_some_and(|stem| stem.eq_ignore_ascii_case(&needle))
        }) {
            return Ok(Some(n.clone()));
        }
        Ok(None)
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
            "SELECT source_docid, source_path, source_line, source_text, parent_text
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
            Ok(BacklinkHit {
                source_docid: row.get(0)?,
                source_label: file_display_label(&path),
                source_path: path,
                source_line: row.get(2)?,
                line_text: row.get(3)?,
                parent_text: row.get(4)?,
                child_lines: Vec::new(),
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
        let n: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM documents WHERE active = 1", [], |r| {
                r.get(0)
            })?;
        Ok(n as u32)
    }

    fn disable_triggers(&self) -> rusqlite::Result<()> {
        self.conn.execute_batch(
            "DROP TRIGGER IF EXISTS documents_ai;
             DROP TRIGGER IF EXISTS documents_ad;
             DROP TRIGGER IF EXISTS documents_au;",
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
             END;",
        )?;
        Ok(())
    }

    fn rebuild_fts(&self) -> rusqlite::Result<()> {
        self.conn
            .execute("INSERT INTO documents_fts(documents_fts) VALUES('rebuild')", [])?;
        Ok(())
    }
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
