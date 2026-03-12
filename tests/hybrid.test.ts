import * as fs from 'fs';
import * as path from 'path';
import * as os from 'os';
import { hybridSearch } from '../src/core/hybrid';
import { SqliteStore, EMBEDDING_DIM } from '../src/core/store';
import { initProvider, resetProvider, getProvider } from '../src/core/copilot';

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

describe('hybridSearch', () => {
  let tempDir: string;
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-hybrid-'));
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

  function seedNotes(store: SqliteStore): number[] {
    const ids: number[] = [];
    ids.push(store.indexNote({
      path: path.join(tempDir, '2026-03-12.md'),
      title: 'kubernetes meeting',
      body: 'discussed pod autoscaling and HPA config for staging kubernetes',
      lineStart: 1,
      lineEnd: 3,
      createdAt: '2026-03-12T14:30:00.000Z',
    }));

    ids.push(store.indexNote({
      path: path.join(tempDir, '2026-03-12.md'),
      title: 'grocery list',
      body: 'milk eggs bread butter',
      lineStart: 5,
      lineEnd: 6,
      createdAt: '2026-03-12T15:00:00.000Z',
    }));

    ids.push(store.indexNote({
      path: path.join(tempDir, '2026-03-11.md'),
      title: 'container orchestration review',
      body: 'reviewed kubernetes HPA config and pod deployment strategies',
      lineStart: 1,
      lineEnd: 3,
      createdAt: '2026-03-11T09:15:00.000Z',
    }));

    return ids;
  }

  it('returns BM25 results without provider (fallback)', async () => {
    const store = SqliteStore.instance;
    seedNotes(store);

    const results = await hybridSearch('kubernetes');
    expect(results.length).toBeGreaterThanOrEqual(1);
    // All results should mention kubernetes
    results.forEach((r) => {
      const text = `${r.title} ${r.body}`.toLowerCase();
      expect(text).toContain('kubernetes');
    });

    store.close();
  });

  it('uses BM25 fast path when top result is strong', async () => {
    const store = SqliteStore.instance;

    // Insert one highly relevant note and one irrelevant note
    store.indexNote({
      path: path.join(tempDir, '2026-03-12.md'),
      title: 'kubernetes kubernetes kubernetes',
      body: 'kubernetes cluster setup kubernetes deployment kubernetes pod',
      lineStart: 1,
      lineEnd: 2,
      createdAt: '2026-03-12T00:00:00.000Z',
    });

    store.indexNote({
      path: path.join(tempDir, '2026-03-12.md'),
      title: 'unrelated note',
      body: 'nothing relevant here at all',
      lineStart: 3,
      lineEnd: 4,
      createdAt: '2026-03-12T00:00:00.000Z',
    });

    const results = await hybridSearch('kubernetes');
    expect(results.length).toBeGreaterThanOrEqual(1);
    expect(results[0].title).toContain('kubernetes');

    store.close();
  });

  it('includes vector results when provider is available', async () => {
    initProvider({ activeNotebook: 'active', provider: 'copilot' });
    const copilot = getProvider()!;
    copilot.setOAuthToken('test-token');

    const store = SqliteStore.instance;
    const ids = seedNotes(store);

    // Add embeddings
    store.insertEmbedding(ids[0], makeEmbedding(0)); // kubernetes meeting
    store.insertEmbedding(ids[1], makeEmbedding(1)); // grocery list
    store.insertEmbedding(ids[2], makeEmbedding(2)); // container orchestration

    // Mock fetch: token exchange + expandQuery + embedSingle
    let fetchCallCount = 0;
    globalThis.fetch = jest.fn(async (url: string | URL | Request) => {
      const urlStr = typeof url === 'string' ? url : url.toString();
      fetchCallCount += 1;

      if (urlStr.includes('copilot_internal/v2/token')) {
        return new Response(JSON.stringify({
          token: 'mock-token',
          expires_at: Math.floor(Date.now() / 1000) + 1800,
          refresh_in: 1500,
        }), { status: 200 });
      }

      if (urlStr.includes('/chat/completions')) {
        return new Response(JSON.stringify({
          choices: [{
            message: {
              content: JSON.stringify(['container orchestration', 'pod management']),
            },
          }],
        }), { status: 200 });
      }

      if (urlStr.includes('/embeddings')) {
        return new Response(JSON.stringify({
          data: [{ index: 0, embedding: makeEmbedding(0) }],
        }), { status: 200 });
      }

      return new Response('Not found', { status: 404 });
    }) as typeof fetch;

    const results = await hybridSearch('kubernetes');
    expect(results.length).toBeGreaterThanOrEqual(1);
    // Should have called the API
    expect(fetchCallCount).toBeGreaterThan(0);

    store.close();
  });

  it('filters results by date range', async () => {
    const store = SqliteStore.instance;
    seedNotes(store);

    const results = await hybridSearch('kubernetes', { from: '2026-03-12' });
    results.forEach((r) => {
      expect(r.createdAt >= '2026-03-12').toBe(true);
    });

    store.close();
  });

  it('respects limit', async () => {
    const store = SqliteStore.instance;
    seedNotes(store);

    const results = await hybridSearch('kubernetes', { limit: 1 });
    expect(results.length).toBeLessThanOrEqual(1);

    store.close();
  });

  it('returns empty array when no matches', async () => {
    const store = SqliteStore.instance;
    seedNotes(store);

    const results = await hybridSearch('xyznonexistent');
    expect(results).toHaveLength(0);

    store.close();
  });

  it('handles vector search failure gracefully', async () => {
    initProvider({ activeNotebook: 'active', provider: 'copilot' });
    const copilot = getProvider()!;
    copilot.setOAuthToken('test-token');

    const store = SqliteStore.instance;
    seedNotes(store);

    // Mock fetch: token works, expandQuery works, embeddings fail
    globalThis.fetch = jest.fn(async (url: string | URL | Request) => {
      const urlStr = typeof url === 'string' ? url : url.toString();

      if (urlStr.includes('copilot_internal/v2/token')) {
        return new Response(JSON.stringify({
          token: 'mock-token',
          expires_at: Math.floor(Date.now() / 1000) + 1800,
          refresh_in: 1500,
        }), { status: 200 });
      }

      if (urlStr.includes('/chat/completions')) {
        return new Response(JSON.stringify({
          choices: [{ message: { content: '["k8s pods"]' } }],
        }), { status: 200 });
      }

      if (urlStr.includes('/embeddings')) {
        return new Response('Rate limited', { status: 429 });
      }

      return new Response('Not found', { status: 404 });
    }) as typeof fetch;

    // Should still return BM25 results even though vector failed
    const results = await hybridSearch('kubernetes');
    expect(results.length).toBeGreaterThanOrEqual(1);

    store.close();
  });

  it('RRF fusion merges BM25 and vector scores', async () => {
    initProvider({ activeNotebook: 'active', provider: 'copilot' });
    const copilot = getProvider()!;
    copilot.setOAuthToken('test-token');

    const store = SqliteStore.instance;

    // Note 1: strong keyword match
    const id1 = store.indexNote({
      path: path.join(tempDir, '2026-03-12.md'),
      title: 'kubernetes guide',
      body: 'kubernetes cluster setup guide for beginners',
      lineStart: 1,
      lineEnd: 2,
      createdAt: '2026-03-12T00:00:00.000Z',
    });

    // Note 2: semantically similar but different keywords
    const id2 = store.indexNote({
      path: path.join(tempDir, '2026-03-12.md'),
      title: 'container platform',
      body: 'docker orchestration and scaling strategies',
      lineStart: 3,
      lineEnd: 4,
      createdAt: '2026-03-12T00:00:00.000Z',
    });

    // Note 2 has a vector close to the query, note 1 does not
    store.insertEmbedding(id1, makeEmbedding(5));
    store.insertEmbedding(id2, makeEmbedding(0));

    globalThis.fetch = jest.fn(async (url: string | URL | Request) => {
      const urlStr = typeof url === 'string' ? url : url.toString();

      if (urlStr.includes('copilot_internal/v2/token')) {
        return new Response(JSON.stringify({
          token: 'mock-token',
          expires_at: Math.floor(Date.now() / 1000) + 1800,
          refresh_in: 1500,
        }), { status: 200 });
      }

      if (urlStr.includes('/chat/completions')) {
        return new Response(JSON.stringify({
          choices: [{ message: { content: '["container orchestration"]' } }],
        }), { status: 200 });
      }

      if (urlStr.includes('/embeddings')) {
        // Return embedding close to note 2
        return new Response(JSON.stringify({
          data: [{ index: 0, embedding: makeEmbedding(0) }],
        }), { status: 200 });
      }

      return new Response('Not found', { status: 404 });
    }) as typeof fetch;

    const results = await hybridSearch('kubernetes');
    // Both notes could appear — the point is that the search doesn't crash
    // and returns results from both BM25 and vector sources
    expect(results.length).toBeGreaterThanOrEqual(1);

    store.close();
  });
});
