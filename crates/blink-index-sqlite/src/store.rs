use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use blink_core::markdown::{normalize_node_key, unwrap_node_target};
use blink_core::{Entry, FindHit};
use rusqlite::{params, Connection};

use crate::parsers::file_display_label;
use crate::types::{BacklinkHit, IndexedMeeting, IndexedTask, IndexedUrl, NodeKind, NodeSummary};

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

pub(crate) fn file_fingerprint(path: &Path) -> std::io::Result<(i64, i64, i64)> {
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

pub(crate) fn is_corruption_error(err: &rusqlite::Error) -> bool {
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

pub(crate) fn escape_like_prefix(s: &str) -> String {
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

pub(crate) struct Store {
    pub(crate) conn: Connection,
}

impl Store {
    pub(crate) fn open(db_path: &Path) -> rusqlite::Result<Self> {
        if let Some(parent) = db_path.parent() {
            let creating = !parent.exists();
            if fs::create_dir_all(parent).is_ok() && creating {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
                }
            }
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

    pub(crate) fn indexed_file_meta(&self) -> rusqlite::Result<HashMap<String, (i64, i64, i64)>> {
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

    /// Lists pages. `#p1`..`#p3` are task priorities, so they only count as pages when linked
    /// as `[[p1]]`.
    pub(crate) fn list_nodes(&self, query: &str, limit: u32) -> rusqlite::Result<Vec<NodeSummary>> {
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
                 WHERE n.kind IN ('zettel', 'virtual') AND NOT (n.kind = 'virtual'
                     AND n.norm_key IN ('p1', 'p2', 'p3')
                     AND NOT EXISTS (SELECT 1 FROM links
                                     WHERE target_norm = n.norm_key AND kind != 'tag'))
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
               AND NOT (n.kind = 'virtual'
                   AND n.norm_key IN ('p1', 'p2', 'p3')
                   AND NOT EXISTS (SELECT 1 FROM links
                                   WHERE target_norm = n.norm_key AND kind != 'tag'))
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

    pub(crate) fn resolve_node(&self, target: &str) -> rusqlite::Result<Option<NodeSummary>> {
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

    pub(crate) fn list_tasks(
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

    pub(crate) fn list_meetings(&self) -> rusqlite::Result<Vec<IndexedMeeting>> {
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

    pub(crate) fn list_urls(&self, query: &str, limit: u32) -> rusqlite::Result<Vec<IndexedUrl>> {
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

    pub(crate) fn linked_references(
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

    pub(crate) fn search_fts(
        &self,
        query: &str,
        limit: u32,
        from: Option<&str>,
        to: Option<&str>,
    ) -> rusqlite::Result<Vec<FindHit>> {
        let fts_query = sanitize_fts_query(query);
        let mut params_vec: Vec<Box<dyn rusqlite::types::ToSql>> = vec![Box::new(fts_query)];
        let side_by_side = match side_by_side_query(query) {
            Some(phrase) => {
                params_vec.push(Box::new(phrase));
                "d.id IN (SELECT rowid FROM documents_fts WHERE documents_fts MATCH ?2)"
            }
            None => "0",
        };
        let mut sql = format!(
            "SELECT d.docid, d.path, d.title, d.body, d.line_start, d.line_end, d.created_at, rank,
                    {side_by_side} AS side_by_side
             FROM documents_fts
             JOIN documents d ON d.id = documents_fts.rowid
             WHERE documents_fts MATCH ?1 AND d.active = 1"
        );

        if let Some(f) = from {
            sql.push_str(" AND d.created_at >= ?");
            params_vec.push(Box::new(f.to_string()));
        }
        if let Some(t) = to {
            sql.push_str(" AND d.created_at <= ?");
            params_vec.push(Box::new(format!("{t}T23:59:59.999Z")));
        }

        sql.push_str(" ORDER BY side_by_side DESC, rank LIMIT ?");
        params_vec.push(Box::new(limit));

        let params_refs: Vec<&dyn rusqlite::types::ToSql> =
            params_vec.iter().map(|p| p.as_ref()).collect();

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_refs.as_slice(), |row| {
            let path: String = row.get(1)?;
            let hit = FindHit {
                docid: row.get(0)?,
                path: PathBuf::from(path),
                title: row.get(2)?,
                body: row.get(3)?,
                line_start: row.get(4)?,
                line_end: row.get(5)?,
                created_at: row.get(6)?,
                score: row.get(7)?,
            };
            Ok((row.get::<_, bool>(8)?, hit))
        })?;

        let (phrase, words): (Vec<_>, Vec<_>) = rows
            .filter_map(|r| r.ok())
            .partition(|(side_by_side, _)| *side_by_side);
        let mut out = Vec::with_capacity(phrase.len() + words.len());
        for group in [phrase, words] {
            let mut docs: Vec<FindHit> = group.into_iter().map(|(_, hit)| hit).collect();
            apply_frecency(&mut docs);
            docs.sort_by(|a, b| {
                a.score
                    .partial_cmp(&b.score)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            out.append(&mut docs);
        }
        Ok(out)
    }

    /// Every word in the notes with the number of files using it, unstemmed.
    pub(crate) fn vocabulary(&self) -> rusqlite::Result<Vec<(String, u64)>> {
        self.conn.execute_batch(
            "CREATE VIRTUAL TABLE IF NOT EXISTS temp.files_vocab
             USING fts5vocab('main', 'files_fts', 'row')",
        )?;
        let mut stmt = self
            .conn
            .prepare("SELECT term, doc FROM temp.files_vocab")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?.max(0) as u64,
            ))
        })?;
        rows.collect()
    }

    pub(crate) fn get_by_docid(&self, docid: &str) -> rusqlite::Result<Option<FindHit>> {
        let id = docid.trim().trim_start_matches('#');
        let mut stmt = self.conn.prepare(
            "SELECT docid, path, title, body, line_start, line_end, created_at
             FROM documents WHERE LOWER(docid) = LOWER(?1) AND active = 1 LIMIT 1",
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

    pub(crate) fn get_file_meta_by_path(
        &self,
        path: &Path,
    ) -> rusqlite::Result<Option<(String, Option<String>, String)>> {
        let path_str = path.to_string_lossy();
        let mut stmt = self
            .conn
            .prepare_cached("SELECT rel_path, stable_id, rev FROM files WHERE path = ?1 LIMIT 1")?;
        let mut rows = stmt.query(params![path_str.as_ref()])?;
        if let Some(row) = rows.next()? {
            Ok(Some((row.get(0)?, row.get(1)?, row.get(2)?)))
        } else {
            Ok(None)
        }
    }

    pub(crate) fn recent(&self, limit: u32, days: u32) -> rusqlite::Result<Vec<FindHit>> {
        let now = chrono::Local::now();
        let max_str = format!("{}T23:59:59.999Z", now.format("%Y-%m-%d"));
        let cutoff_opt = chrono::TimeDelta::try_days(i64::from(days))
            .and_then(|delta| now.checked_sub_signed(delta))
            .map(|dt| dt.to_rfc3339());
        let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<FindHit> {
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
        };
        if let Some(cutoff_str) = cutoff_opt {
            let mut stmt = self.conn.prepare(
                "SELECT docid, path, title, body, line_start, line_end, created_at
                 FROM documents WHERE active = 1 AND created_at >= ?1 AND created_at <= ?2
                 ORDER BY created_at DESC, line_start DESC LIMIT ?3",
            )?;
            let rows = stmt.query_map(params![cutoff_str, max_str, limit], map_row)?;
            Ok(rows.filter_map(|r| r.ok()).collect())
        } else {
            let mut stmt = self.conn.prepare(
                "SELECT docid, path, title, body, line_start, line_end, created_at
                 FROM documents WHERE active = 1 AND created_at <= ?1
                 ORDER BY created_at DESC, line_start DESC LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![max_str, limit], map_row)?;
            Ok(rows.filter_map(|r| r.ok()).collect())
        }
    }

    pub(crate) fn count(&self) -> rusqlite::Result<u32> {
        let n: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM documents WHERE active = 1", [], |r| {
                    r.get(0)
                })?;
        Ok(n as u32)
    }

    pub(crate) fn disable_triggers(&self) -> rusqlite::Result<()> {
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

    pub(crate) fn enable_triggers(&self) -> rusqlite::Result<()> {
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

    pub(crate) fn rebuild_fts(&self) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO documents_fts(documents_fts) VALUES('rebuild')",
            [],
        )?;
        self.conn
            .execute("INSERT INTO files_fts(files_fts) VALUES('rebuild')", [])?;
        Ok(())
    }
}

pub(crate) fn insert_entry_conn(conn: &Connection, entry: &Entry) -> rusqlite::Result<i64> {
    let mut stmt = conn.prepare_cached(
        "INSERT INTO documents (docid, path, title, body, line_start, line_end, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    stmt.execute(params![
        entry.docid,
        entry.path.to_string_lossy().to_string(),
        entry.title,
        entry.body,
        entry.line_start,
        entry.line_end,
        entry.created_at,
    ])?;
    Ok(conn.last_insert_rowid())
}

pub(crate) fn delete_file_rows_conn(conn: &Connection, path: &str) -> rusqlite::Result<()> {
    let rel_path: Option<String> = conn
        .prepare_cached("SELECT rel_path FROM files WHERE path = ?1 LIMIT 1")?
        .query_row(params![path], |row| row.get(0))
        .ok();
    if let Some(rel) = rel_path {
        conn.prepare_cached("DELETE FROM fm_scalar WHERE path = ?1")?
            .execute(params![rel])?;
        conn.prepare_cached("DELETE FROM edges WHERE src_path = ?1")?
            .execute(params![rel])?;
        conn.prepare_cached("DELETE FROM files WHERE rel_path = ?1")?
            .execute(params![rel])?;
    }
    conn.prepare_cached("DELETE FROM documents WHERE path = ?1")?
        .execute(params![path])?;
    conn.prepare_cached("DELETE FROM links WHERE source_path = ?1")?
        .execute(params![path])?;
    conn.prepare_cached("DELETE FROM nodes WHERE path = ?1")?
        .execute(params![path])?;
    conn.prepare_cached("DELETE FROM tasks WHERE path = ?1")?
        .execute(params![path])?;
    conn.prepare_cached("DELETE FROM meetings WHERE path = ?1")?
        .execute(params![path])?;
    conn.prepare_cached("DELETE FROM urls WHERE path = ?1")?
        .execute(params![path])?;
    Ok(())
}

pub(crate) fn build_file_resolver_conn(
    conn: &Connection,
) -> rusqlite::Result<HashMap<String, String>> {
    let mut resolver: HashMap<String, String> = HashMap::new();
    let mut file_rows: Vec<(String, Option<String>, String)> = Vec::new();
    {
        let mut stmt = conn
            .prepare_cached("SELECT rel_path, stable_id, title FROM files ORDER BY rel_path ASC")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            file_rows.push(row?);
        }
    }

    // Pass 1: exact and case-folded rel_path.
    for (rel_path, _, _) in &file_rows {
        resolver.insert(rel_path.clone(), rel_path.clone());
        resolver.insert(rel_path.to_ascii_lowercase(), rel_path.clone());
    }
    // Pass 2: stable_id takes strict precedence over titles and aliases.
    for (rel_path, stable_id, _) in &file_rows {
        if let Some(ref sid) = stable_id {
            resolver.insert(sid.clone(), rel_path.clone());
            let norm_sid = normalize_node_key(sid);
            if !norm_sid.is_empty() {
                resolver.entry(norm_sid).or_insert_with(|| rel_path.clone());
            }
        }
    }
    // Pass 3: document title.
    for (rel_path, _, title) in &file_rows {
        let norm_title = normalize_node_key(title);
        if !norm_title.is_empty() {
            resolver
                .entry(norm_title)
                .or_insert_with(|| rel_path.clone());
        }
    }
    // Pass 4: frontmatter aliases.
    {
        let mut stmt = conn.prepare_cached(
            "SELECT path, value FROM fm_scalar
             WHERE LOWER(key) = 'aliases'
             ORDER BY path ASC, ord ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (rel_path, alias) = row?;
            let norm_alias = normalize_node_key(&alias);
            if !norm_alias.is_empty() {
                resolver
                    .entry(norm_alias)
                    .or_insert_with(|| rel_path.clone());
            }
        }
    }
    Ok(resolver)
}

fn resolve_from_map(resolver: &HashMap<String, String>, dst: &str) -> Option<String> {
    if let Some(rel) = resolver.get(dst) {
        return Some(rel.clone());
    }
    let norm = normalize_node_key(unwrap_node_target(dst));
    if !norm.is_empty() {
        if let Some(rel) = resolver.get(&norm) {
            return Some(rel.clone());
        }
    }
    None
}

pub(crate) fn resolve_file_rel_conn(
    conn: &Connection,
    target: &str,
) -> rusqlite::Result<Option<String>> {
    if let Ok(rel) = conn.query_row(
        "SELECT rel_path FROM files WHERE rel_path = ?1 OR stable_id = ?1 OR path = ?1 LIMIT 1",
        params![target],
        |row| row.get::<_, String>(0),
    ) {
        return Ok(Some(rel));
    }
    let resolver = build_file_resolver_conn(conn)?;
    if let Some(rel) = resolve_from_map(&resolver, target) {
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

pub(crate) fn resolve_edge_destinations_conn(conn: &Connection) -> rusqlite::Result<()> {
    let resolver = build_file_resolver_conn(conn)?;
    let mut updates: Vec<(String, u32, String, String, Option<String>)> = Vec::new();
    {
        let mut stmt =
            conn.prepare_cached("SELECT src_path, src_line, kind, dst, dst_path FROM edges")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?.max(0) as u32,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        })?;
        for row in rows {
            let (src_path, src_line, kind, dst, cur_dst_path) = row?;
            let resolved = resolve_from_map(&resolver, &dst);
            if resolved != cur_dst_path {
                updates.push((src_path, src_line, kind, dst, resolved));
            }
        }
    }
    if !updates.is_empty() {
        let mut upd = conn.prepare_cached(
            "UPDATE edges SET dst_path = ?1
             WHERE src_path = ?2 AND src_line = ?3 AND kind = ?4 AND dst = ?5",
        )?;
        for (src_path, src_line, kind, dst, dst_path) in updates {
            upd.execute(params![dst_path, src_path, src_line, kind, dst])?;
        }
    }
    Ok(())
}

pub(crate) fn map_node_summary_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<NodeSummary> {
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

/// Turns what a person typed into an FTS5 query.
///
/// Several words match text containing all of them, in any order; see also
/// [`side_by_side_query`], which callers use to rank the exact phrase first. Double quotes
/// ask for exactly those words side by side, `OR` for any word, and `-word` excludes one.
pub fn sanitize_fts_query(input: &str) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return "\"\"".to_string();
    }
    if let Some(phrase) = blink_core::substrate::quoted_phrase(trimmed) {
        return format!("\"{phrase}\"");
    }

    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    let has_or = tokens.contains(&"OR")
        || (tokens.len() > 1 && tokens.iter().any(|t| t.eq_ignore_ascii_case("OR")));

    let mut pos_tokens: Vec<&str> = Vec::new();
    let mut neg_terms: Vec<String> = Vec::new();
    for &tok in &tokens {
        if has_or && tok.eq_ignore_ascii_case("OR") {
            continue;
        }
        if let Some(neg) = tok
            .strip_prefix('-')
            .filter(|s| !s.is_empty() && !s.starts_with('-'))
        {
            let escaped = neg.replace('"', "\"\"");
            neg_terms.push(format!("\"{escaped}\""));
        } else {
            pos_tokens.push(tok);
        }
    }

    if neg_terms.is_empty() {
        if !has_or {
            let phrase = format_fts_term(trimmed);
            let words: Vec<String> = pos_tokens
                .iter()
                .filter(|t| t.chars().any(char::is_alphanumeric))
                .map(|t| format_fts_term(t))
                .collect();
            return if words.len() < 2 {
                phrase
            } else {
                format!("{phrase} OR ({})", words.join(" AND "))
            };
        }
        if pos_tokens.is_empty() {
            return "\"\"".to_string();
        }
        return pos_tokens
            .iter()
            .map(|t| format_fts_term(t))
            .collect::<Vec<_>>()
            .join(" OR ");
    }

    if pos_tokens.is_empty() {
        return format_fts_term(trimmed);
    }

    let joiner = if has_or { " OR " } else { " AND " };
    let pos_joined = pos_tokens
        .iter()
        .map(|t| format_fts_term(t))
        .collect::<Vec<_>>()
        .join(joiner);
    let mut out = if pos_tokens.len() > 1 {
        format!("({pos_joined})")
    } else {
        pos_joined
    };
    for neg in &neg_terms {
        out.push_str(" NOT ");
        out.push_str(neg);
    }
    out
}

/// For plain queries of several words, a query matching only text that has them side by
/// side. BM25 alone does not put those first: it favours short text and title matches.
pub(crate) fn side_by_side_query(input: &str) -> Option<String> {
    let trimmed = input.trim();
    let is_operator = |t: &str| {
        t.eq_ignore_ascii_case("OR")
            || t.strip_prefix('-')
                .is_some_and(|word| !word.is_empty() && !word.starts_with('-'))
    };
    let words = trimmed
        .split_whitespace()
        .filter(|t| t.chars().any(char::is_alphanumeric))
        .count();
    (words > 1 && !trimmed.contains('"') && !trimmed.split_whitespace().any(is_operator))
        .then(|| format_fts_term(trimmed))
}

fn format_fts_term(raw: &str) -> String {
    let escaped = raw.replace('"', "\"\"");
    if raw.chars().last().is_some_and(|c| c.is_alphanumeric()) {
        format!("(\"{escaped}\" OR \"{escaped}\"*)")
    } else {
        format!("\"{escaped}\"")
    }
}

pub(crate) fn apply_frecency(docs: &mut [FindHit]) {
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
