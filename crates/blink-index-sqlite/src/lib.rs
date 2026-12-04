use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use blink_core::markdown::parse_entries;
use blink_core::{CoreError, DerivedIndex, FindHit, FindPort, FindQuery, FindScope, ReadPort, ReadRequest};
use rusqlite::{params, Connection};

pub const SCHEMA_VERSION: i32 = 3;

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

/// Derived SQLite FTS5 index built purely from Markdown files via [`ReadPort`].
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
                store.delete_by_path(old_path)?;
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

        let mut total = 0u32;
        for file in files {
            let content = reader.read(&ReadRequest::file(&file))?.body;
            let entries = parse_entries(&content, &file);
            let path_str = file.to_string_lossy().to_string();
            let (mtime_ns, size_bytes) = file_fingerprint(&file)?;

            for entry in entries {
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
            store.delete_by_path(&path_str)?;
            store.delete_file_meta(&path_str)?;
            return Ok(0);
        }

        let (mtime_ns, size_bytes) = file_fingerprint(path)?;
        index_single_file(&store, reader, path, mtime_ns, size_bytes)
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
    store.delete_by_path(&path_str)?;
    let content = reader.read(&ReadRequest::file(path))?.body;
    let entries = parse_entries(&content, path);
    let mut total = 0u32;
    for entry in entries {
        store.insert_entry(&entry)?;
        total += 1;
    }
    store.upsert_file_meta(&path_str, mtime_ns, size_bytes)?;
    Ok(total)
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
                     DROP TABLE IF EXISTS indexed_files;",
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
        let cutoff = chrono::Local::now() - chrono::Duration::days(days as i64);
        let cutoff_str = cutoff.to_rfc3339();
        let mut stmt = self.conn.prepare(
            "SELECT docid, path, title, body, line_start, line_end, created_at
             FROM documents WHERE active = 1 AND created_at >= ?1
             ORDER BY created_at DESC, line_start DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![cutoff_str, limit], |row| {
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

    fn delete_by_path(&self, path: &str) -> rusqlite::Result<()> {
        self.conn
            .execute("DELETE FROM documents WHERE path = ?1", params![path])?;
        Ok(())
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
            .map(|p| {
                let escaped = p.replace('"', "\"\"");
                format!("\"{escaped}\"")
            })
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
                let escaped = tok.replace('"', "\"\"");
                out.push(format!("\"{escaped}\""));
            }
        }
        return out.join(" AND ");
    }

    let escaped = trimmed.replace('"', "\"\"");
    format!("\"{escaped}\"")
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
        assert_eq!(sanitize_fts_query("hello world"), "\"hello world\"");
    }

    #[test]
    fn sanitize_or() {
        assert_eq!(
            sanitize_fts_query("standup OR kubernetes"),
            "\"standup\" OR \"kubernetes\""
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
