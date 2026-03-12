import * as fs from 'fs';
import * as path from 'path';
import * as os from 'os';
import { searchNotes, searchNotesAsync } from '../src/core/search';
import { SqliteStore, EMBEDDING_DIM } from '../src/core/store';
import { CopilotProvider, resetProvider, initProvider, getProvider } from '../src/core/copilot';

// Mock PathService to point to temp dir
jest.mock('../src/core/paths', () => {
  let notebookPath = '';
  return {
    __esModule: true,
    default: {
      get instance() {
        return { activeNotebook: notebookPath };
      },
    },
    _setNotebookPath: (p: string) => { notebookPath = p; },
  };
});

describe('search with vector mode', () => {
  let tempDir: string;
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-search-vec-'));
    // eslint-disable-next-line @typescript-eslint/no-require-imports
    const { _setNotebookPath } = require('../src/core/paths');
    _setNotebookPath(tempDir);
    resetProvider();
  });

  afterEach(() => {
    globalThis.fetch = originalFetch;
    resetProvider();
    fs.rmSync(tempDir, { recursive: true, force: true });
  });

  function makeEmbedding(primary: number): number[] {
    const arr = new Array(EMBEDDING_DIM).fill(0);
    arr[primary] = 1;
    return arr;
  }

  function setupMockFetch(embeddingToReturn: number[]): void {
    globalThis.fetch = jest.fn(async (url: string | URL | Request) => {
      const urlStr = typeof url === 'string' ? url : url.toString();

      if (urlStr.includes('copilot_internal/v2/token')) {
        return new Response(JSON.stringify({
          token: 'mock-token',
          expires_at: Math.floor(Date.now() / 1000) + 1800,
          refresh_in: 1500,
        }), { status: 200 });
      }

      if (urlStr.includes('/embeddings')) {
        return new Response(JSON.stringify({
          data: [{ index: 0, embedding: embeddingToReturn }],
        }), { status: 200 });
      }

      return new Response('Not found', { status: 404 });
    }) as typeof fetch;
  }

  it('searchNotes throws when called with mode=vector', () => {
    expect(() => searchNotes('test', { mode: 'vector' })).toThrow('Use searchNotesAsync()');
  });

  it('searchNotesAsync returns BM25 results for default mode', async () => {
    const store = SqliteStore.instance;
    store.indexNote({
      path: path.join(tempDir, '2026-03-12.md'),
      title: 'kubernetes meeting',
      body: 'discussed pod autoscaling',
      lineStart: 1,
      lineEnd: 2,
      createdAt: '2026-03-12T14:30:00.000Z',
    });

    const results = await searchNotesAsync('kubernetes');
    expect(results).toHaveLength(1);
    expect(results[0].title).toBe('kubernetes meeting');

    store.close();
  });

  it('searchNotesAsync with vector mode throws without provider', async () => {
    resetProvider();
    await expect(
      searchNotesAsync('test', { mode: 'vector' }),
    ).rejects.toThrow('Copilot provider not configured');
  });

  it('searchNotesAsync with vector mode throws when not authenticated', async () => {
    initProvider({ activeNotebook: 'active', provider: 'copilot' });
    await expect(
      searchNotesAsync('test', { mode: 'vector' }),
    ).rejects.toThrow('Not authenticated');
  });

  it('searchNotesAsync with vector mode returns semantic results', async () => {
    // Set up provider with auth
    initProvider({ activeNotebook: 'active', provider: 'copilot' });
    const copilot = getProvider()!;
    copilot.setOAuthToken('test-token');

    const store = SqliteStore.instance;

    const id1 = store.indexNote({
      path: path.join(tempDir, '2026-03-12.md'),
      title: 'cats are great',
      body: 'cats are wonderful pets',
      lineStart: 1,
      lineEnd: 2,
      createdAt: '2026-03-12T00:00:00.000Z',
    });

    const id2 = store.indexNote({
      path: path.join(tempDir, '2026-03-12.md'),
      title: 'dogs are loyal',
      body: 'dogs are loyal companions',
      lineStart: 3,
      lineEnd: 4,
      createdAt: '2026-03-12T00:00:00.000Z',
    });

    // Insert embeddings
    const catEmb = makeEmbedding(0);
    const dogEmb = makeEmbedding(1);
    store.insertEmbedding(id1, catEmb);
    store.insertEmbedding(id2, dogEmb);

    // Mock fetch to return cat embedding for query
    setupMockFetch(catEmb);

    const results = await searchNotesAsync('feline animals', { mode: 'vector', limit: 2 });

    expect(results).toHaveLength(2);
    expect(results[0].title).toBe('cats are great');
    expect(results[0].score).toBeCloseTo(1, 3); // 1 - 0 distance = 1
    expect(results[0].file).toBe('2026-03-12.md');

    store.close();
  });

  it('searchNotesAsync with vector mode filters by date', async () => {
    initProvider({ activeNotebook: 'active', provider: 'copilot' });
    const copilot = getProvider()!;
    copilot.setOAuthToken('test-token');

    const store = SqliteStore.instance;

    const id1 = store.indexNote({
      path: path.join(tempDir, '2026-03-10.md'),
      title: 'old note',
      body: 'old content',
      lineStart: 1,
      lineEnd: 2,
      createdAt: '2026-03-10T00:00:00.000Z',
    });

    const id2 = store.indexNote({
      path: path.join(tempDir, '2026-03-12.md'),
      title: 'new note',
      body: 'new content',
      lineStart: 1,
      lineEnd: 2,
      createdAt: '2026-03-12T00:00:00.000Z',
    });

    const emb = makeEmbedding(0);
    store.insertEmbedding(id1, emb);
    store.insertEmbedding(id2, emb);

    setupMockFetch(emb);

    // Filter from 2026-03-11
    const fromResults = await searchNotesAsync('query', {
      mode: 'vector',
      from: '2026-03-11',
    });
    expect(fromResults).toHaveLength(1);
    expect(fromResults[0].title).toBe('new note');

    // Filter to 2026-03-11
    const toResults = await searchNotesAsync('query', {
      mode: 'vector',
      to: '2026-03-11',
    });
    expect(toResults).toHaveLength(1);
    expect(toResults[0].title).toBe('old note');

    store.close();
  });

  it('searchNotesAsync with vector mode respects limit', async () => {
    initProvider({ activeNotebook: 'active', provider: 'copilot' });
    const copilot = getProvider()!;
    copilot.setOAuthToken('test-token');

    const store = SqliteStore.instance;
    const emb = makeEmbedding(0);

    for (let i = 0; i < 5; i += 1) {
      const id = store.indexNote({
        path: path.join(tempDir, '2026-03-12.md'),
        title: `note ${i}`,
        body: `content ${i}`,
        lineStart: i * 2 + 1,
        lineEnd: i * 2 + 2,
        createdAt: '2026-03-12T00:00:00.000Z',
      });
      store.insertEmbedding(id, makeEmbedding(i % EMBEDDING_DIM));
    }

    setupMockFetch(emb);

    const results = await searchNotesAsync('query', { mode: 'vector', limit: 2 });
    expect(results).toHaveLength(2);

    store.close();
  });
});
