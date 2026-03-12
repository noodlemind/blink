import * as path from 'path';
import SqliteStore, { type DocumentRow } from './store';
import { getProvider } from './copilot';
import type { SearchResult, SearchOptions } from './search';

const RRF_K = 60;
const ORIGINAL_QUERY_WEIGHT = 2.0;
const VARIANT_WEIGHT = 1.0;
const TOP1_BONUS = 0.05;
const TOP3_BONUS = 0.02;
const BM25_FAST_PATH_THRESHOLD = 0.85;
const BM25_GAP_RATIO = 1.5;

function docToResult(doc: DocumentRow, score: number): SearchResult {
  return {
    file: path.basename(doc.path),
    lineStart: doc.line_start,
    lineEnd: doc.line_end,
    title: doc.title,
    body: doc.body,
    score,
    createdAt: doc.created_at,
  };
}

interface RankedDoc {
  docId: number;
  score: number;
}

function rrfScore(rank: number, weight: number): number {
  return weight / (RRF_K + rank + 1);
}

function applyTopBonus(rank: number): number {
  if (rank === 0) return TOP1_BONUS;
  if (rank <= 2) return TOP3_BONUS;
  return 0;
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

function shouldUseFastPath(store: SqliteStore, query: string): boolean {
  const results = store.searchFTS(query, { limit: 2 });
  if (results.length === 0) return false;

  const topScore = Math.abs(results[0].rank);
  if (topScore < BM25_FAST_PATH_THRESHOLD) return false;

  if (results.length === 1) return true;

  const secondScore = Math.abs(results[1].rank);
  return topScore / secondScore >= BM25_GAP_RATIO;
}

export async function hybridSearch(
  query: string,
  options: SearchOptions = {},
): Promise<SearchResult[]> {
  const store = SqliteStore.instance;
  const limit = options.limit ?? 10;
  const copilot = getProvider();

  // Step 1: BM25 probe — fast path if top result is strong
  if (shouldUseFastPath(store, query)) {
    const ftsResults = store.searchFTS(query, { limit });
    const results = ftsResults.map((r) => docToResult(r, Math.abs(r.rank)));
    return filterByDate(results, options.from, options.to);
  }

  // Score accumulator: docId → total RRF score
  const scores = new Map<number, number>();

  function addResults(rankedDocs: RankedDoc[]): void {
    rankedDocs.forEach((rd) => {
      const existing = scores.get(rd.docId) ?? 0;
      scores.set(rd.docId, existing + rd.score);
    });
  }

  // Step 2: Original query BM25 (2x weight)
  const originalFts = store.searchFTS(query, { limit: limit * 2 });
  addResults(originalFts.map((r, i) => ({
    docId: r.id,
    score: rrfScore(i, ORIGINAL_QUERY_WEIGHT) + applyTopBonus(i),
  })));

  // Step 3: Query expansion + variant searches (if provider available)
  if (copilot && copilot.isAuthenticated()) {
    const variants = await copilot.expandQuery(query);

    // Keyword variants → FTS5
    variants.forEach((variant) => {
      const variantFts = store.searchFTS(variant, { limit });
      addResults(variantFts.map((r, i) => ({
        docId: r.id,
        score: rrfScore(i, VARIANT_WEIGHT),
      })));
    });

    // Semantic search: embed original query → vector search
    try {
      const queryEmbedding = await copilot.embedSingle(query);
      const vecResults = store.searchVec(queryEmbedding, { limit: limit * 2 });
      addResults(vecResults.map((vr, i) => ({
        docId: vr.doc_id,
        score: rrfScore(i, ORIGINAL_QUERY_WEIGHT) + applyTopBonus(i),
      })));
    } catch {
      // Vector search failed — continue with BM25 results only
    }
  }

  // Step 4: Sort by score, resolve documents, filter, limit
  const sorted = Array.from(scores.entries())
    .sort((a, b) => b[1] - a[1])
    .slice(0, limit * 2);

  const results: SearchResult[] = [];
  sorted.forEach(([docId, score]) => {
    const doc = store.getDocById(docId);
    if (doc && doc.active) {
      results.push(docToResult(doc, score));
    }
  });

  return filterByDate(results, options.from, options.to).slice(0, limit);
}
