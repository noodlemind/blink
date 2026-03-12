import * as path from 'path';
import SqliteStore, { type FtsSearchResult } from './store';

export interface SearchResult {
  file: string;
  lineStart: number;
  lineEnd: number;
  title: string;
  body: string;
  score: number;
  createdAt: string;
}

export interface SearchOptions {
  limit?: number;
  from?: string;
  to?: string;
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

export function searchNotes(query: string, options: SearchOptions = {}): SearchResult[] {
  const store = SqliteStore.instance;
  const rows = store.searchFTS(query, options);
  return rows.map(toSearchResult);
}
