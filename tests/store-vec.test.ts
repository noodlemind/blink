import * as fs from 'fs';
import * as path from 'path';
import * as os from 'os';
import { SqliteStore, EMBEDDING_DIM } from '../src/core/store';

describe('SqliteStore vector operations', () => {
  let tempDir: string;
  let dbPath: string;

  beforeEach(() => {
    tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-vec-'));
    dbPath = path.join(tempDir, 'index.sqlite');
  });

  afterEach(() => {
    fs.rmSync(tempDir, { recursive: true, force: true });
  });

  function openStore(): SqliteStore {
    return SqliteStore.open(dbPath);
  }

  function makeEmbedding(primary: number, fill = 0): number[] {
    const arr = new Array(EMBEDDING_DIM).fill(fill);
    arr[primary] = 1;
    return arr;
  }

  it('loads sqlite-vec extension lazily', () => {
    const store = openStore();

    // Before calling any vector method, vecLoaded should be false
    // After calling ensureVectorExtension, it should work
    store.ensureVectorExtension();
    expect(store.embeddingCount()).toBe(0);

    store.close();
  });

  it('inserts and retrieves embeddings', () => {
    const store = openStore();

    const docId = store.indexNote({
      path: '/notes/2026-03-12.md',
      title: 'test note',
      body: 'content for embedding',
      lineStart: 1,
      lineEnd: 2,
      createdAt: '2026-03-12T00:00:00.000Z',
    });

    const embedding = makeEmbedding(0);
    store.insertEmbedding(docId, embedding);

    expect(store.hasEmbedding(docId)).toBe(true);
    expect(store.embeddingCount()).toBe(1);

    store.close();
  });

  it('searches by vector similarity', () => {
    const store = openStore();

    const id1 = store.indexNote({
      path: '/notes/2026-03-12.md',
      title: 'note about cats',
      body: 'cats are great pets',
      lineStart: 1,
      lineEnd: 2,
      createdAt: '2026-03-12T00:00:00.000Z',
    });

    const id2 = store.indexNote({
      path: '/notes/2026-03-12.md',
      title: 'note about dogs',
      body: 'dogs are loyal companions',
      lineStart: 3,
      lineEnd: 4,
      createdAt: '2026-03-12T00:00:00.000Z',
    });

    const id3 = store.indexNote({
      path: '/notes/2026-03-12.md',
      title: 'note about fish',
      body: 'fish swim in the ocean',
      lineStart: 5,
      lineEnd: 6,
      createdAt: '2026-03-12T00:00:00.000Z',
    });

    // Embed with distinct vectors
    store.insertEmbedding(id1, makeEmbedding(0));
    store.insertEmbedding(id2, makeEmbedding(1));
    store.insertEmbedding(id3, makeEmbedding(2));

    // Search for something closest to embedding[0] (cats)
    const results = store.searchVec(makeEmbedding(0), { limit: 3 });

    expect(results).toHaveLength(3);
    expect(results[0].doc_id).toBe(id1); // exact match
    expect(results[0].distance).toBeCloseTo(0, 3);

    store.close();
  });

  it('respects limit in vector search', () => {
    const store = openStore();

    for (let i = 0; i < 10; i += 1) {
      const id = store.indexNote({
        path: `/notes/note-${i}.md`,
        title: `note ${i}`,
        body: `content ${i}`,
        lineStart: 1,
        lineEnd: 2,
        createdAt: '2026-03-12T00:00:00.000Z',
      });
      store.insertEmbedding(id, makeEmbedding(i % EMBEDDING_DIM));
    }

    const results = store.searchVec(makeEmbedding(0), { limit: 3 });
    expect(results).toHaveLength(3);

    store.close();
  });

  it('reports un-embedded documents', () => {
    const store = openStore();

    const id1 = store.indexNote({
      path: '/notes/2026-03-12.md',
      title: 'embedded note',
      body: 'has embedding',
      lineStart: 1,
      lineEnd: 2,
      createdAt: '2026-03-12T00:00:00.000Z',
    });

    store.indexNote({
      path: '/notes/2026-03-12.md',
      title: 'un-embedded note',
      body: 'no embedding',
      lineStart: 3,
      lineEnd: 4,
      createdAt: '2026-03-12T00:00:00.000Z',
    });

    store.insertEmbedding(id1, makeEmbedding(0));

    const unembedded = store.getUnembeddedDocIds();
    expect(unembedded).toHaveLength(1);

    store.close();
  });

  it('replaces embedding on INSERT OR REPLACE', () => {
    const store = openStore();

    const id = store.indexNote({
      path: '/notes/2026-03-12.md',
      title: 'test note',
      body: 'content',
      lineStart: 1,
      lineEnd: 2,
      createdAt: '2026-03-12T00:00:00.000Z',
    });

    store.insertEmbedding(id, makeEmbedding(0));
    store.insertEmbedding(id, makeEmbedding(1));

    expect(store.embeddingCount()).toBe(1);

    // Search should find the new embedding
    const results = store.searchVec(makeEmbedding(1), { limit: 1 });
    expect(results[0].doc_id).toBe(id);
    expect(results[0].distance).toBeCloseTo(0, 3);

    store.close();
  });

  it('getDocById returns document', () => {
    const store = openStore();

    const id = store.indexNote({
      path: '/notes/2026-03-12.md',
      title: 'retrievable note',
      body: 'body content',
      lineStart: 1,
      lineEnd: 2,
      createdAt: '2026-03-12T00:00:00.000Z',
    });

    const doc = store.getDocById(id);
    expect(doc).toBeDefined();
    expect(doc!.title).toBe('retrievable note');
    expect(doc!.body).toBe('body content');

    store.close();
  });

  it('getDocById returns undefined for missing id', () => {
    const store = openStore();
    const doc = store.getDocById(999);
    expect(doc).toBeUndefined();
    store.close();
  });

  it('getAllActiveDocIds returns only active docs', () => {
    const store = openStore();

    store.indexNote({
      path: '/notes/2026-03-12.md',
      title: 'note 1',
      body: 'content 1',
      lineStart: 1,
      lineEnd: 2,
      createdAt: '2026-03-12T00:00:00.000Z',
    });

    store.indexNote({
      path: '/notes/2026-03-12.md',
      title: 'note 2',
      body: 'content 2',
      lineStart: 3,
      lineEnd: 4,
      createdAt: '2026-03-12T00:00:00.000Z',
    });

    const ids = store.getAllActiveDocIds();
    expect(ids).toHaveLength(2);

    store.close();
  });

  it('vector table persists across reopen', () => {
    const store1 = openStore();

    const id = store1.indexNote({
      path: '/notes/2026-03-12.md',
      title: 'persistent',
      body: 'survives reopen',
      lineStart: 1,
      lineEnd: 2,
      createdAt: '2026-03-12T00:00:00.000Z',
    });

    store1.insertEmbedding(id, makeEmbedding(0));
    store1.close();

    const store2 = SqliteStore.open(dbPath);
    expect(store2.embeddingCount()).toBe(1);
    expect(store2.hasEmbedding(id)).toBe(true);

    store2.close();
  });
});
