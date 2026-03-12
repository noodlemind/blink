import Database, { type Database as DatabaseType } from 'better-sqlite3';
import * as fs from 'fs';
import * as path from 'path';
import PathService from './paths';

export interface DocumentRow {
  readonly id: number;
  readonly path: string;
  readonly title: string;
  readonly body: string;
  readonly line_start: number;
  readonly line_end: number;
  readonly created_at: string;
  readonly active: number;
}

export interface FtsSearchResult extends DocumentRow {
  readonly rank: number;
}

export interface IndexNoteParams {
  path: string;
  title: string;
  body: string;
  lineStart: number;
  lineEnd: number;
  createdAt: string;
}

function sanitizeFtsQuery(input: string): string {
  const escaped = input.replace(/"/g, '""');
  return `"${escaped}"`;
}

const SCHEMA_VERSION = 1;

const SCHEMA_SQL = `
  CREATE TABLE IF NOT EXISTS documents (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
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
`;

const RANK_SQL = `INSERT INTO documents_fts(documents_fts, rank) VALUES('rank', 'bm25(10.0, 1.0)')`;

export class SqliteStore {
  private static instanceRef: SqliteStore;

  private db: DatabaseType;

  private notebookPath: string;

  private constructor(dbPath: string) {
    this.notebookPath = path.dirname(dbPath);
    const dir = path.dirname(dbPath);
    if (!fs.existsSync(dir)) {
      fs.mkdirSync(dir, { recursive: true });
    }

    this.db = new Database(dbPath);
    this.applyPragmas();
    this.ensureSchema();

    // Set file permissions to owner-only on Unix
    try {
      fs.chmodSync(dbPath, 0o600);
    } catch {
      // Windows doesn't support chmod — safe to ignore
    }
  }

  public static get instance(): SqliteStore {
    const dbPath = path.join(PathService.instance.activeNotebook, 'index.sqlite');
    if (!SqliteStore.instanceRef || SqliteStore.instanceRef.notebookPath !== path.dirname(dbPath)) {
      SqliteStore.instanceRef?.close();
      SqliteStore.instanceRef = new SqliteStore(dbPath);
    }
    return SqliteStore.instanceRef;
  }

  public static open(dbPath: string): SqliteStore {
    return new SqliteStore(dbPath);
  }

  private applyPragmas(): void {
    this.db.pragma('journal_mode = WAL');
    this.db.pragma('synchronous = NORMAL');
    this.db.pragma('busy_timeout = 500');
    this.db.pragma('cache_size = -64000');
    this.db.pragma('foreign_keys = ON');
    this.db.pragma('temp_store = MEMORY');
  }

  private ensureSchema(): void {
    const version = this.db.pragma('user_version', { simple: true }) as number;
    if (version < SCHEMA_VERSION) {
      this.db.exec(SCHEMA_SQL);
      // Set default rank — ignore if already set
      try {
        this.db.exec(RANK_SQL);
      } catch {
        // rank already configured
      }
      this.db.pragma(`user_version = ${SCHEMA_VERSION}`);
    }
  }

  public indexNote(params: IndexNoteParams): number {
    const stmt = this.db.prepare(`
      INSERT INTO documents (path, title, body, line_start, line_end, created_at)
      VALUES (?, ?, ?, ?, ?, ?)
    `);
    const result = stmt.run(
      params.path,
      params.title,
      params.body,
      params.lineStart,
      params.lineEnd,
      params.createdAt,
    );
    return result.lastInsertRowid as number;
  }

  public searchFTS(
    query: string,
    options: { limit?: number; from?: string; to?: string } = {},
  ): FtsSearchResult[] {
    const sanitized = sanitizeFtsQuery(query);
    const limit = options.limit ?? 10;

    let sql = `
      SELECT d.*, rank
      FROM documents_fts
      JOIN documents d ON d.id = documents_fts.rowid
      WHERE documents_fts MATCH ? AND d.active = 1
    `;
    const params: (string | number)[] = [sanitized];

    if (options.from) {
      sql += ' AND d.created_at >= ?';
      params.push(options.from);
    }
    if (options.to) {
      sql += ' AND d.created_at <= ?';
      params.push(`${options.to}T23:59:59.999Z`);
    }

    sql += ' ORDER BY rank LIMIT ?';
    params.push(limit);

    return this.db.prepare(sql).all(...params) as FtsSearchResult[];
  }

  public deleteAll(): void {
    this.db.exec('DELETE FROM documents');
  }

  public beginTransaction(): void {
    this.db.exec('BEGIN IMMEDIATE');
  }

  public commitTransaction(): void {
    this.db.exec('COMMIT');
  }

  public rollbackTransaction(): void {
    this.db.exec('ROLLBACK');
  }

  public disableTriggers(): void {
    this.db.exec('DROP TRIGGER IF EXISTS documents_ai');
    this.db.exec('DROP TRIGGER IF EXISTS documents_ad');
    this.db.exec('DROP TRIGGER IF EXISTS documents_au');
  }

  public enableTriggers(): void {
    // Re-create the triggers from the schema
    this.db.exec(`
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
    `);
  }

  public rebuildFts(): void {
    this.db.exec("INSERT INTO documents_fts(documents_fts) VALUES('rebuild')");
  }

  public count(): number {
    const row = this.db.prepare('SELECT COUNT(*) as cnt FROM documents WHERE active = 1').get() as { cnt: number };
    return row.cnt;
  }

  public close(): void {
    try {
      this.db.pragma('optimize');
      this.db.close();
    } catch {
      // already closed
    }
  }
}

export default SqliteStore;
