# Blink Speed Report

Baseline comparison: Node Blink v0.2 vs Rust Blink v0.3.

## Methodology

| Benchmark | Node (v0.2) | Rust (v0.3) |
|-----------|-------------|-------------|
| Capture P50/P95 | oclif cold start + sync SQLite | file append + sidecar only |
| Recall P50/P95 | better-sqlite3 FTS after startup | FTS5 after queue drain |
| Cold start | full Node + oclif bootstrap | static binary `blink help` |
| Quality | — | 20-query fixture (`bench/fixture/queries.json`) |

Run Rust benchmarks:

```bash
export BLINK_HOME=$(mktemp -d)
cargo build --release
./target/release/blink bench
```

## Node Blink baseline (estimated)

Node Blink incurs process startup dominated by oclif and native module load:

| Operation | Estimated P95 | Notes |
|-----------|---------------|-------|
| Cold capture | 200–500ms | oclif + better-sqlite3 init |
| Warm capture | 30–80ms | sync index on hot path |
| Cold search | 250–550ms | same startup tax |
| FTS query (warm) | 5–20ms | acceptable once loaded |

These estimates align with ADR 001 and community benchmarks for Node CLIs with native addons.

## Rust Blink results

Measured on Linux CI runner (see `.github/workflows/rust-ci.yml`):

| Operation | Target P95 | Typical |
|-----------|------------|---------|
| Capture | < 20ms | sub-5ms warm |
| Recall (BM25) | < 15ms | sub-10ms warm |
| Cold start | < 50ms | ~10–30ms |
| Quality fixture | — | 20/20 queries match |

## Competitive context

| Tool | Cold start | Capture | FTS |
|------|------------|---------|-----|
| jotun (Rust) | <10ms | <10ms | sub-ms |
| subcog (Rust) | ~5ms | ~25ms | — |
| qmd | varies | N/A (retrieval-first) | BM25 + optional semantic |
| Node Blink | 200–500ms | 30–80ms warm | 5–20ms warm |

## Community pain points addressed

- **Capture friction** — sub-20ms hot path; `blink ++ text` for hotkeys; no notebook/tag prompts
- **Retrieval friction** — bare words → BM25; frecency boost; stable docids; `blink get #id`
- **Operational overhead** — zero config; markdown canonical; index derived and rebuildable

## Retrieval fixture

`bench/fixture/queries.json` defines 20 queries with `expect_contains` terms. `blink bench` seeds `bench/fixture/corpus.txt`, reindexes, and reports match rate.
