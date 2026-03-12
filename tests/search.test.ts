import * as fs from 'fs';
import * as path from 'path';
import * as os from 'os';
import { SqliteStore } from '../src/core/store';
import { searchNotes } from '../src/core/search';

// searchNotes() uses SqliteStore.instance which needs PathService.
// For unit tests, we seed the store directly and test the mapping logic.
describe('searchNotes', () => {
  let tempDir: string;
  let dbPath: string;
  let originalBlinkHome: string | undefined;

  beforeEach(() => {
    tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-search-'));
    const notebookDir = path.join(tempDir, 'notebooks', 'active');
    fs.mkdirSync(notebookDir, { recursive: true });
    dbPath = path.join(notebookDir, 'index.sqlite');

    originalBlinkHome = process.env.BLINK_HOME;
    process.env.BLINK_HOME = tempDir;

    // Reset singletons
    (SqliteStore as any).instanceRef = undefined;
    const PathService = require('../src/core/paths').default;
    (PathService as any).instanceRef = undefined;
    const ConfigService = require('../src/core/config').default;
    (ConfigService as any).instanceRef = undefined;
  });

  afterEach(() => {
    try {
      (SqliteStore as any).instanceRef?.close();
    } catch { /* ignore */ }
    (SqliteStore as any).instanceRef = undefined;

    fs.rmSync(tempDir, { recursive: true, force: true });

    if (originalBlinkHome === undefined) {
      delete process.env.BLINK_HOME;
    } else {
      process.env.BLINK_HOME = originalBlinkHome;
    }

    const PathService = require('../src/core/paths').default;
    (PathService as any).instanceRef = undefined;
    const ConfigService = require('../src/core/config').default;
    (ConfigService as any).instanceRef = undefined;
  });

  it('returns SearchResult[] with correct shape', () => {
    const store = SqliteStore.instance;

    store.indexNote({
      path: path.join(tempDir, 'notebooks', 'active', '2026-03-12.md'),
      title: 'kubernetes meeting',
      body: 'discussed pod autoscaling',
      lineStart: 3,
      lineEnd: 5,
      createdAt: '2026-03-12T14:30:00.000Z',
    });

    const results = searchNotes('kubernetes');

    expect(results).toHaveLength(1);
    expect(results[0]).toEqual({
      file: '2026-03-12.md',
      lineStart: 3,
      lineEnd: 5,
      title: 'kubernetes meeting',
      body: 'discussed pod autoscaling',
      score: expect.any(Number),
      createdAt: '2026-03-12T14:30:00.000Z',
    });
    expect(results[0].score).toBeGreaterThan(0);
  });

  it('passes limit and date filters through', () => {
    const store = SqliteStore.instance;

    for (let i = 1; i <= 5; i++) {
      store.indexNote({
        path: `/notes/2026-03-${String(i + 10).padStart(2, '0')}.md`,
        title: `meeting ${i}`,
        body: `discussion about topic ${i}`,
        lineStart: 1,
        lineEnd: 2,
        createdAt: `2026-03-${String(i + 10).padStart(2, '0')}T00:00:00.000Z`,
      });
    }

    const limited = searchNotes('discussion', { limit: 2 });
    expect(limited).toHaveLength(2);

    const filtered = searchNotes('discussion', { from: '2026-03-13', to: '2026-03-14' });
    expect(filtered).toHaveLength(2);
  });

  it('returns empty array when no matches', () => {
    const results = searchNotes('nonexistent');
    expect(results).toEqual([]);
  });
});
