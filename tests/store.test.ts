import * as fs from 'fs';
import * as path from 'path';
import * as os from 'os';
import { SqliteStore } from '../src/core/store';

describe('SqliteStore', () => {
  let tempDir: string;
  let dbPath: string;

  beforeEach(() => {
    tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-store-'));
    dbPath = path.join(tempDir, 'index.sqlite');
  });

  afterEach(async () => {
    for (let attempt = 0; attempt < 5; attempt += 1) {
      try {
        fs.rmSync(tempDir, { recursive: true, force: true });
        return;
      } catch (error) {
        const err = error as NodeJS.ErrnoException;
        if (err.code !== 'EBUSY' || attempt === 4) {
          throw error;
        }

        await new Promise((resolve) => { setTimeout(resolve, 50); });
      }
    }
  });

  function openStore(): SqliteStore {
    return SqliteStore.open(dbPath);
  }

  it('creates schema on first open', () => {
    const store = openStore();
    expect(fs.existsSync(dbPath)).toBe(true);
    store.close();
  });

  it('indexes a note and retrieves it via FTS', () => {
    const store = openStore();

    store.indexNote({
      path: '/notes/2026-03-12.md',
      title: 'kubernetes meeting',
      body: 'discussed pod autoscaling and HPA config for staging',
      lineStart: 3,
      lineEnd: 5,
      createdAt: '2026-03-12T14:30:00.000Z',
    });

    const results = store.searchFTS('kubernetes');
    expect(results).toHaveLength(1);
    expect(results[0].title).toBe('kubernetes meeting');
    expect(results[0].line_start).toBe(3);
    expect(results[0].line_end).toBe(5);
    expect(results[0].rank).toBeLessThan(0);

    store.close();
  });

  it('returns multiple results ranked by relevance', () => {
    const store = openStore();

    store.indexNote({
      path: '/notes/2026-03-12.md',
      title: 'kubernetes meeting',
      body: 'kubernetes kubernetes kubernetes cluster setup',
      lineStart: 3,
      lineEnd: 4,
      createdAt: '2026-03-12T14:30:00.000Z',
    });

    store.indexNote({
      path: '/notes/2026-03-12.md',
      title: 'grocery list',
      body: 'milk eggs bread',
      lineStart: 6,
      lineEnd: 7,
      createdAt: '2026-03-12T15:00:00.000Z',
    });

    store.indexNote({
      path: '/notes/2026-03-11.md',
      title: 'review config',
      body: 'review kubernetes HPA config',
      lineStart: 3,
      lineEnd: 4,
      createdAt: '2026-03-11T09:15:00.000Z',
    });

    const results = store.searchFTS('kubernetes');
    expect(results).toHaveLength(2);
    // Higher frequency doc should rank first (more negative rank)
    expect(results[0].title).toBe('kubernetes meeting');

    store.close();
  });

  it('respects limit option', () => {
    const store = openStore();

    for (let i = 0; i < 20; i++) {
      store.indexNote({
        path: `/notes/2026-03-${String(i + 1).padStart(2, '0')}.md`,
        title: `note ${i}`,
        body: `testing search results number ${i}`,
        lineStart: 1,
        lineEnd: 2,
        createdAt: `2026-03-${String(i + 1).padStart(2, '0')}T00:00:00.000Z`,
      });
    }

    const results = store.searchFTS('testing', { limit: 5 });
    expect(results).toHaveLength(5);

    store.close();
  });

  it('filters by date range', () => {
    const store = openStore();

    store.indexNote({
      path: '/notes/2026-03-10.md',
      title: 'old note',
      body: 'testing old content',
      lineStart: 1,
      lineEnd: 2,
      createdAt: '2026-03-10T00:00:00.000Z',
    });

    store.indexNote({
      path: '/notes/2026-03-12.md',
      title: 'new note',
      body: 'testing new content',
      lineStart: 1,
      lineEnd: 2,
      createdAt: '2026-03-12T00:00:00.000Z',
    });

    const fromResults = store.searchFTS('testing', { from: '2026-03-11' });
    expect(fromResults).toHaveLength(1);
    expect(fromResults[0].title).toBe('new note');

    const toResults = store.searchFTS('testing', { to: '2026-03-11' });
    expect(toResults).toHaveLength(1);
    expect(toResults[0].title).toBe('old note');

    store.close();
  });

  it('uses porter stemming', () => {
    const store = openStore();

    store.indexNote({
      path: '/notes/2026-03-12.md',
      title: 'running notes',
      body: 'she runs every morning in the park',
      lineStart: 1,
      lineEnd: 2,
      createdAt: '2026-03-12T00:00:00.000Z',
    });

    // "run" should match "runs" and "running" via porter stemming
    const results = store.searchFTS('run');
    expect(results).toHaveLength(1);

    store.close();
  });

  it('sanitizes FTS query to prevent injection', () => {
    const store = openStore();

    store.indexNote({
      path: '/notes/2026-03-12.md',
      title: 'test note',
      body: 'normal content',
      lineStart: 1,
      lineEnd: 2,
      createdAt: '2026-03-12T00:00:00.000Z',
    });

    // These should not throw
    expect(() => store.searchFTS('"*" OR "*"')).not.toThrow();
    expect(() => store.searchFTS('NEAR(a, b)')).not.toThrow();
    expect(() => store.searchFTS('test" OR "hack')).not.toThrow();

    store.close();
  });

  it('deleteAll clears all documents', () => {
    const store = openStore();

    store.indexNote({
      path: '/notes/2026-03-12.md',
      title: 'test',
      body: 'content',
      lineStart: 1,
      lineEnd: 2,
      createdAt: '2026-03-12T00:00:00.000Z',
    });

    expect(store.count()).toBe(1);
    store.deleteAll();
    expect(store.count()).toBe(0);

    store.close();
  });

  it('tags in body text are searchable via FTS', () => {
    const store = openStore();

    store.indexNote({
      path: '/notes/2026-03-12.md',
      title: 'project update',
      body: 'deployed new feature #kubernetes #devops',
      lineStart: 1,
      lineEnd: 2,
      createdAt: '2026-03-12T00:00:00.000Z',
    });

    const results = store.searchFTS('kubernetes');
    expect(results).toHaveLength(1);

    store.close();
  });

  it('sets owner-only permissions when supported by the platform', () => {
    const store = openStore();

    try {
      const stats = fs.statSync(dbPath);
      const mode = stats.mode & 0o777;

      if (process.platform === 'win32') {
        expect(mode).not.toBe(0);
      } else {
        expect(mode).toBe(0o600);
      }
    } finally {
      store.close();
    }
  });

  it('transaction commit works', () => {
    const store = openStore();

    store.beginTransaction();
    store.indexNote({
      path: '/notes/test.md',
      title: 'tx test',
      body: 'transaction content',
      lineStart: 1,
      lineEnd: 2,
      createdAt: '2026-03-12T00:00:00.000Z',
    });
    store.commitTransaction();

    expect(store.count()).toBe(1);
    store.close();
  });

  it('transaction rollback discards changes', () => {
    const store = openStore();

    store.indexNote({
      path: '/notes/test.md',
      title: 'before tx',
      body: 'existing content',
      lineStart: 1,
      lineEnd: 2,
      createdAt: '2026-03-12T00:00:00.000Z',
    });

    store.beginTransaction();
    store.indexNote({
      path: '/notes/test.md',
      title: 'during tx',
      body: 'transaction content',
      lineStart: 3,
      lineEnd: 4,
      createdAt: '2026-03-12T00:00:00.000Z',
    });
    store.rollbackTransaction();

    expect(store.count()).toBe(1);
    store.close();
  });

  it('disableTriggers and enableTriggers work', () => {
    const store = openStore();

    store.disableTriggers();
    store.indexNote({
      path: '/notes/test.md',
      title: 'no trigger',
      body: 'this should not be in FTS',
      lineStart: 1,
      lineEnd: 2,
      createdAt: '2026-03-12T00:00:00.000Z',
    });

    // FTS should be empty since triggers were disabled
    const noResults = store.searchFTS('trigger');
    expect(noResults).toHaveLength(0);

    store.enableTriggers();
    store.rebuildFts();

    const results = store.searchFTS('trigger');
    expect(results).toHaveLength(1);

    store.close();
  });

  it('reopening on same path reuses schema', () => {
    const store1 = openStore();
    store1.indexNote({
      path: '/notes/test.md',
      title: 'persistent',
      body: 'data survives reopen',
      lineStart: 1,
      lineEnd: 2,
      createdAt: '2026-03-12T00:00:00.000Z',
    });
    store1.close();

    const store2 = SqliteStore.open(dbPath);
    expect(store2.count()).toBe(1);
    const results = store2.searchFTS('persistent');
    expect(results).toHaveLength(1);
    store2.close();
  });
});
