import * as fs from 'fs';
import * as path from 'path';
import * as os from 'os';
import { parseMarkdownEntries } from '../src/commands/reindex';
import { SqliteStore } from '../src/core/store';

describe('parseMarkdownEntries', () => {
  it('parses entries delimited by <!-- blink:entry -->', () => {
    const content = [
      '# 2026-03-12',
      '<!-- blink:entry -->',
      '14:30 meeting notes about kubernetes',
      '<!-- blink:entry -->',
      '14:35 reviewed HPA config',
    ].join('\n');

    const entries = parseMarkdownEntries(content);

    expect(entries).toHaveLength(2);
    expect(entries[0].title).toBe('meeting notes about kubernetes');
    expect(entries[0].body).toBe('14:30 meeting notes about kubernetes');
    expect(entries[0].lineStart).toBe(2);

    expect(entries[1].title).toBe('reviewed HPA config');
    expect(entries[1].body).toBe('14:35 reviewed HPA config');
  });

  it('handles multi-line entries', () => {
    const content = [
      '# 2026-03-12',
      '<!-- blink:entry -->',
      '### 📝 standup (09:00-09:15)',
      '- discussed kubernetes deployment',
      '- reviewed PR #42',
      '- planned sprint tasks',
    ].join('\n');

    const entries = parseMarkdownEntries(content);

    expect(entries).toHaveLength(1);
    expect(entries[0].title).toBe('📝 standup (09:00-09:15)');
    expect(entries[0].body).toContain('reviewed PR #42');
  });

  it('returns empty array when no delimiters found', () => {
    const content = '# 2026-03-12\nJust a header, no entries.';
    const entries = parseMarkdownEntries(content);
    expect(entries).toHaveLength(0);
  });

  it('skips empty entries', () => {
    const content = [
      '<!-- blink:entry -->',
      '',
      '<!-- blink:entry -->',
      'actual content here',
    ].join('\n');

    const entries = parseMarkdownEntries(content);
    expect(entries).toHaveLength(1);
    expect(entries[0].body).toBe('actual content here');
  });

  it('strips timestamp prefix from title', () => {
    const content = [
      '<!-- blink:entry -->',
      '14:30 my meeting notes',
    ].join('\n');

    const entries = parseMarkdownEntries(content);
    expect(entries[0].title).toBe('my meeting notes');
  });

  it('strips markdown header prefix from title', () => {
    const content = [
      '<!-- blink:entry -->',
      '### 📝 standup call',
    ].join('\n');

    const entries = parseMarkdownEntries(content);
    expect(entries[0].title).toBe('📝 standup call');
  });
});

describe('Reindex command', () => {
  let tempDir: string;
  let notebookDir: string;
  let originalBlinkHome: string | undefined;

  beforeEach(() => {
    tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-reindex-cmd-'));
    notebookDir = path.join(tempDir, 'notebooks', 'active');
    fs.mkdirSync(notebookDir, { recursive: true });

    originalBlinkHome = process.env.BLINK_HOME;
    process.env.BLINK_HOME = tempDir;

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

  it('run() rebuilds index from markdown files', async () => {
    const mdContent = [
      '# 2026-03-12',
      '<!-- blink:entry -->',
      '14:30 kubernetes meeting',
      '<!-- blink:entry -->',
      '15:00 lunch plans',
    ].join('\n');

    fs.writeFileSync(path.join(notebookDir, '2026-03-12.md'), mdContent);

    const Reindex = require('../src/commands/reindex').default;
    const cmd = new Reindex([], {} as any);
    const logSpy = jest.spyOn(console, 'log').mockImplementation();

    await cmd.run();

    const store = SqliteStore.instance;
    expect(store.count()).toBe(2);
    expect(store.searchFTS('kubernetes')).toHaveLength(1);
    expect(logSpy).toHaveBeenCalledWith(expect.stringContaining('reindexed 2 entries'));

    logSpy.mockRestore();
  });

  it('run() handles empty notebook', async () => {
    const Reindex = require('../src/commands/reindex').default;
    const cmd = new Reindex([], {} as any);
    const logSpy = jest.spyOn(console, 'log').mockImplementation();

    await cmd.run();

    expect(logSpy).toHaveBeenCalledWith('No markdown files found in the active notebook.');

    logSpy.mockRestore();
  });

  it('run() clears old data before reindexing', async () => {
    // Pre-populate store
    const store = SqliteStore.instance;
    store.indexNote({
      path: '/old/note.md',
      title: 'old data',
      body: 'should be cleared',
      lineStart: 1,
      lineEnd: 2,
      createdAt: '2026-01-01T00:00:00.000Z',
    });
    expect(store.count()).toBe(1);

    // Create fresh markdown file
    const mdContent = [
      '# 2026-03-12',
      '<!-- blink:entry -->',
      '14:30 new data after reindex',
    ].join('\n');
    fs.writeFileSync(path.join(notebookDir, '2026-03-12.md'), mdContent);

    const Reindex = require('../src/commands/reindex').default;
    const cmd = new Reindex([], {} as any);
    jest.spyOn(console, 'log').mockImplementation();

    await cmd.run();

    expect(store.count()).toBe(1);
    expect(store.searchFTS('old data')).toHaveLength(0);
    expect(store.searchFTS('reindex')).toHaveLength(1);

    jest.restoreAllMocks();
  });
});

describe('reindex integration', () => {
  let tempDir: string;
  let notebookDir: string;
  let originalBlinkHome: string | undefined;

  beforeEach(() => {
    tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-reindex-'));
    notebookDir = path.join(tempDir, 'notebooks', 'active');
    fs.mkdirSync(notebookDir, { recursive: true });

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

  it('indexes entries from markdown files into SQLite', () => {
    // Create a markdown file with entries
    const mdContent = [
      '# 2026-03-12',
      '<!-- blink:entry -->',
      '14:30 kubernetes meeting notes',
      '<!-- blink:entry -->',
      '15:00 grocery list: milk eggs bread',
    ].join('\n');

    fs.writeFileSync(path.join(notebookDir, '2026-03-12.md'), mdContent);

    const store = SqliteStore.instance;

    // Parse and index manually (simulating what the command does)
    const entries = parseMarkdownEntries(mdContent);
    for (const entry of entries) {
      store.indexNote({
        path: path.join(notebookDir, '2026-03-12.md'),
        title: entry.title,
        body: entry.body,
        lineStart: entry.lineStart,
        lineEnd: entry.lineEnd,
        createdAt: '2026-03-12T00:00:00.000Z',
      });
    }

    expect(store.count()).toBe(2);

    const results = store.searchFTS('kubernetes');
    expect(results).toHaveLength(1);
    expect(results[0].title).toBe('kubernetes meeting notes');
  });
});
