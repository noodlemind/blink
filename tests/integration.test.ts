import * as fs from 'fs';
import * as path from 'path';
import * as os from 'os';
import { inboxAppend, inboxAppendRaw, clearPostWriteHooks } from '../src/core/inbox';
import { SqliteStore } from '../src/core/store';
import { searchNotes } from '../src/core/search';
import { init } from '../src/core/init';

describe('capture → search integration', () => {
  let tempDir: string;
  let originalBlinkHome: string | undefined;

  beforeEach(() => {
    tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-integration-'));
    const notebookDir = path.join(tempDir, 'notebooks', 'active');
    fs.mkdirSync(notebookDir, { recursive: true });
    fs.mkdirSync(path.join(tempDir, 'templates'), { recursive: true });
    fs.mkdirSync(path.join(tempDir, 'recovery'), { recursive: true });

    originalBlinkHome = process.env.BLINK_HOME;
    process.env.BLINK_HOME = tempDir;

    // Reset all singletons
    clearPostWriteHooks();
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

    clearPostWriteHooks();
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

  it('quick capture → search finds the note', async () => {
    // init() registers the post-write hook
    await init();

    await inboxAppend('kubernetes cluster setup discussion');

    const results = searchNotes('kubernetes');
    expect(results).toHaveLength(1);
    expect(results[0].body).toContain('kubernetes cluster setup discussion');
  });

  it('multiple captures are all searchable', async () => {
    await init();

    await inboxAppend('morning standup about deployment');
    await inboxAppend('reviewed kubernetes HPA config');
    await inboxAppend('lunch at the cafe');

    const k8sResults = searchNotes('kubernetes');
    expect(k8sResults).toHaveLength(1);

    const allResults = searchNotes('standup OR kubernetes OR lunch', { limit: 10 });
    // Sanitized query wraps in quotes, so "OR" is literal — won't match separately
    // Instead search for something that appears in all
    // Each note is independent, search for specific terms
    expect(searchNotes('deployment')).toHaveLength(1);
    expect(searchNotes('cafe')).toHaveLength(1);
  });

  it('raw append (session) is searchable', async () => {
    await init();

    await inboxAppendRaw('### 📝 standup (09:00-09:15)\n- discussed PR #42\n- reviewed metrics');

    const results = searchNotes('metrics');
    expect(results).toHaveLength(1);
    expect(results[0].body).toContain('reviewed metrics');
  });

  it('tags in body text are searchable', async () => {
    await init();

    await inboxAppend('deployed new feature #kubernetes #devops');

    const results = searchNotes('kubernetes');
    expect(results).toHaveLength(1);
  });

  it('wikilinks in body text are searchable', async () => {
    await init();

    await inboxAppend('discussed architecture with [[john]] about [[project-alpha]]');

    const results = searchNotes('project-alpha');
    expect(results).toHaveLength(1);
  });

  it('SQLite index failure does not prevent note from being saved to file', async () => {
    await init();

    // Close the store to force an error on next write
    (SqliteStore as any).instanceRef?.close();
    (SqliteStore as any).instanceRef = undefined;

    const errorSpy = jest.spyOn(console, 'error').mockImplementation();

    // This should still save to file even though SQLite might fail
    const noteRef = await inboxAppend('note despite db issues');
    expect(noteRef).toBeDefined();

    const content = fs.readFileSync(noteRef.filepath, 'utf8');
    expect(content).toContain('note despite db issues');

    errorSpy.mockRestore();
  });

  it('delete and reindex workflow', async () => {
    await init();

    await inboxAppend('kubernetes note one');
    await inboxAppend('kubernetes note two');

    expect(searchNotes('kubernetes')).toHaveLength(2);

    // Delete the SQLite index
    const store = SqliteStore.instance;
    store.deleteAll();
    expect(store.count()).toBe(0);

    // Reindex would rebuild from files — verify the store is clean
    expect(searchNotes('kubernetes')).toHaveLength(0);
  });
});
