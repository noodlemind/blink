import * as path from 'path';
import SqliteStore, { type FtsSearchResult, type VecSearchResult, type DocumentRow } from './store';
import { getProvider } from './copilot';
import { hybridSearch } from './hybrid';

export interface SearchResult {
  file: string;
  lineStart: number;
  lineEnd: number;
  title: string;
  body: string;
  score: number;
  createdAt: string;
}

export type SearchMode = 'bm25' | 'vector' | 'hybrid';

export interface SearchOptions {
  limit?: number;
  from?: string;
  to?: string;
  mode?: SearchMode;
}

function toSearchResult(row: FtsSearchResult): SearchResult {
  return {
    file: path.basename(row.path),
    lineStart: row.line_start,
    lineEnd: row.line_end,
    title: row.title,
    body: row.body,
    score: Math.abs(row.rank),
    createdAt: row.created_at,
  };
}

function docToSearchResult(row: DocumentRow, score: number): SearchResult {
  return {
    file: path.basename(row.path),
    lineStart: row.line_start,
    lineEnd: row.line_end,
    title: row.title,
    body: row.body,
    score,
    createdAt: row.created_at,
  };
}

function filterByDate(results: SearchResult[], from?: string, to?: string): SearchResult[] {
  let filtered = results;
  if (from) {
    filtered = filtered.filter((r) => r.createdAt >= from);
  }
  if (to) {
    const toEnd = `${to}T23:59:59.999Z`;
    filtered = filtered.filter((r) => r.createdAt <= toEnd);
  }
  return filtered;
}

async function searchVector(
  query: string,
  options: SearchOptions,
): Promise<SearchResult[]> {
  const copilot = getProvider();
  if (!copilot) {
    throw new Error('Copilot provider not configured. Set provider to "copilot" in config.json.');
  }

  if (!copilot.isAuthenticated()) {
    throw new Error('Not authenticated. Run "blink embed" first to authenticate with Copilot.');
  }

  const queryEmbedding = await copilot.embedSingle(query);
  const store = SqliteStore.instance;
  const limit = options.limit ?? 10;

  const vecResults: VecSearchResult[] = store.searchVec(queryEmbedding, { limit: limit * 2 });

  const results: SearchResult[] = [];
  vecResults.forEach((vr) => {
    const doc = store.getDocById(vr.doc_id);
    if (doc && doc.active) {
      results.push(docToSearchResult(doc, 1 - vr.distance));
    }
  });

  const filtered = filterByDate(results, options.from, options.to);
  return filtered.slice(0, limit);
}

export function searchNotes(query: string, options: SearchOptions = {}): SearchResult[] {
  if (options.mode === 'vector' || options.mode === 'hybrid') {
    throw new Error('Use searchNotesAsync() for vector/hybrid mode.');
  }

  const store = SqliteStore.instance;
  const rows = store.searchFTS(query, options);
  return rows.map(toSearchResult);
}

export async function searchNotesAsync(
  query: string,
  options: SearchOptions = {},
): Promise<SearchResult[]> {
  if (options.mode === 'vector') {
    return searchVector(query, options);
  }

  if (options.mode === 'hybrid') {
    return hybridSearch(query, options);
  }

  return searchNotes(query, options);
}
