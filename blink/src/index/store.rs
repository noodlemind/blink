use std::path::Path;

use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};

pub const SCHEMA_VERSION: i32 = 2;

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

#[derive(Debug, Clone)]
pub struct IndexNote {
    pub path: String,
    pub title: String,
    pub body: String,
    pub line_start: u32,
    pub line_end: u32,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct Document {
    /// SQLite rowid; kept so the struct mirrors the `documents` row even though
    /// callers currently address rows by `docid`.
    #[allow(dead_code)]
    pub id: i64,
    pub docid: String,
    pub path: String,
    pub title: String,
    pub body: String,
    pub line_start: u32,
    pub line_end: u32,
    pub created_at: String,
    pub rank: f64,
}

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(db_path: &Path) -> rusqlite::Result<Self> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent).ok();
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

        if version < SCHEMA_VERSION {
            self.conn.execute_batch(SCHEMA_SQL)?;
            let _ = self.conn.execute(
                "INSERT INTO documents_fts(documents_fts, rank) VALUES('rank', 'bm25(10.0, 1.0)')",
                [],
            );
            if version == 0 {
                self.conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            } else if version == 1 {
                // migrate v1 -> v2: add docid column if missing
                let _ = self.conn.execute(
                    "ALTER TABLE documents ADD COLUMN docid TEXT NOT NULL DEFAULT ''",
                    [],
                );
                self.backfill_docids()?;
                self.conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            }
        }
        Ok(())
    }

    fn backfill_docids(&self) -> rusqlite::Result<()> {
        let mut stmt = self.conn.prepare("SELECT id, path, line_start, body FROM documents")?;
        let rows: Vec<(i64, String, u32, String)> = stmt
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })?
            .filter_map(|r| r.ok())
            .collect();

        for (id, path, line_start, body) in rows {
            let docid = compute_docid(&path, line_start, &body);
            self.conn
                .execute("UPDATE documents SET docid = ?1 WHERE id = ?2", params![docid, id])?;
        }
        Ok(())
    }

    pub fn index_note(&self, note: IndexNote) -> rusqlite::Result<i64> {
        let docid = compute_docid(&note.path, note.line_start, &note.body);
        self.conn.execute(
            "INSERT INTO documents (docid, path, title, body, line_start, line_end, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                docid,
                note.path,
                note.title,
                note.body,
                note.line_start,
                note.line_end,
                note.created_at,
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn search_fts(
        &self,
        query: &str,
        limit: u32,
        from: Option<&str>,
        to: Option<&str>,
    ) -> rusqlite::Result<Vec<Document>> {
        let fts_query = sanitize_fts_query(query);
        let mut sql = String::from(
            "SELECT d.id, d.docid, d.path, d.title, d.body, d.line_start, d.line_end, d.created_at, rank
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
            Ok(Document {
                id: row.get(0)?,
                docid: row.get(1)?,
                path: row.get(2)?,
                title: row.get(3)?,
                body: row.get(4)?,
                line_start: row.get(5)?,
                line_end: row.get(6)?,
                created_at: row.get(7)?,
                rank: row.get(8)?,
            })
        })?;

        let mut docs: Vec<Document> = rows.filter_map(|r| r.ok()).collect();
        apply_frecency(&mut docs);
        // FTS5 BM25 rank: lower (more negative) is better; preserve after frecency boost
        docs.sort_by(|a, b| {
            a.rank
                .partial_cmp(&b.rank)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        Ok(docs)
    }

    pub fn get_by_docid(&self, docid: &str) -> rusqlite::Result<Option<Document>> {
        let id = docid.trim_start_matches('#');
        let mut stmt = self.conn.prepare(
            "SELECT id, docid, path, title, body, line_start, line_end, created_at, 0.0
             FROM documents WHERE docid = ?1 AND active = 1 LIMIT 1",
        )?;
        let mut rows = stmt.query([id])?;
        if let Some(row) = rows.next()? {
            return Ok(Some(Document {
                id: row.get(0)?,
                docid: row.get(1)?,
                path: row.get(2)?,
                title: row.get(3)?,
                body: row.get(4)?,
                line_start: row.get(5)?,
                line_end: row.get(6)?,
                created_at: row.get(7)?,
                rank: 0.0,
            }));
        }
        Ok(None)
    }

    pub fn recent(&self, limit: u32, days: u32) -> rusqlite::Result<Vec<Document>> {
        let cutoff = chrono::Local::now() - chrono::Duration::days(days as i64);
        let cutoff_str = cutoff.to_rfc3339();
        let mut stmt = self.conn.prepare(
            "SELECT id, docid, path, title, body, line_start, line_end, created_at, 0.0
             FROM documents WHERE active = 1 AND created_at >= ?1
             ORDER BY created_at DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![cutoff_str, limit], |row| {
            Ok(Document {
                id: row.get(0)?,
                docid: row.get(1)?,
                path: row.get(2)?,
                title: row.get(3)?,
                body: row.get(4)?,
                line_start: row.get(5)?,
                line_end: row.get(6)?,
                created_at: row.get(7)?,
                rank: 0.0,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn count(&self) -> rusqlite::Result<u32> {
        let n: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM documents WHERE active = 1", [], |r| r.get(0))?;
        Ok(n as u32)
    }

    pub fn delete_by_path(&self, path: &str) -> rusqlite::Result<()> {
        self.conn
            .execute("DELETE FROM documents WHERE path = ?1", params![path])?;
        Ok(())
    }

    pub fn delete_all(&self) -> rusqlite::Result<()> {
        self.conn.execute("DELETE FROM documents", [])?;
        Ok(())
    }

    pub fn disable_triggers(&self) -> rusqlite::Result<()> {
        self.conn.execute_batch(
            "DROP TRIGGER IF EXISTS documents_ai;
             DROP TRIGGER IF EXISTS documents_ad;
             DROP TRIGGER IF EXISTS documents_au;",
        )?;
        Ok(())
    }

    pub fn enable_triggers(&self) -> rusqlite::Result<()> {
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

    pub fn rebuild_fts(&self) -> rusqlite::Result<()> {
        self.conn
            .execute("INSERT INTO documents_fts(documents_fts) VALUES('rebuild')", [])?;
        Ok(())
    }
}

pub fn compute_docid(path: &str, line_start: u32, body: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(path.as_bytes());
    hasher.update(line_start.to_string().as_bytes());
    hasher.update(body.as_bytes());
    let hex = format!("{:x}", hasher.finalize());
    hex.chars().take(6).collect()
}

pub fn sanitize_fts_query(input: &str) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return "\"\"".to_string();
    }

    // OR query: standup OR kubernetes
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

    // negation: performance -sports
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

fn apply_frecency(docs: &mut [Document]) {
    let now = chrono::Local::now();
    for doc in docs.iter_mut() {
        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(&doc.created_at) {
            let age_days = (now.with_timezone(&chrono::Utc) - dt.with_timezone(&chrono::Utc))
                .num_days()
                .max(0) as f64;
            if age_days <= 7.0 {
                let boost = 1.0 + (7.0 - age_days) * 0.05;
                doc.rank *= boost;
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
            Document {
                id: 1,
                docid: "aaa".into(),
                path: "a.md".into(),
                title: "weak".into(),
                body: "weak".into(),
                line_start: 1,
                line_end: 1,
                created_at: chrono::Local::now().to_rfc3339(),
                rank: -2.0,
            },
            Document {
                id: 2,
                docid: "bbb".into(),
                path: "b.md".into(),
                title: "strong".into(),
                body: "strong".into(),
                line_start: 1,
                line_end: 1,
                created_at: chrono::Local::now().to_rfc3339(),
                rank: -10.0,
            },
        ];
        apply_frecency(&mut docs);
        docs.sort_by(|a, b| {
            a.rank
                .partial_cmp(&b.rank)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        assert!(docs[0].rank < docs[1].rank);
        assert_eq!(docs[0].body, "strong");
    }
}
