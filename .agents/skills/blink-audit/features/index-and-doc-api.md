# Derived Index, `blink doc` API, WAL & MCP

## Sub-features
- Derived SQLite FTS5 + edge/frontmatter index (`SCHEMA_VERSION = 9`), rebuildable from Markdown
- `--no-default-features` Markdown query/graph fallback (`blink/src/engine/doc.rs`, `doc_graph.rs`, `graph.rs`, plus `inbox.db` capture failure spool in `fallback.rs`)
- Structured `blink doc <put|get|amend|supersede|retire|list|search|links|graph|path|trail|notebooks|batch>`
- Append-only `trails/<prefix>-<8hex>/<ts>-<rand>.md` event files & sealed-note protection
- Two-file `supersede` crash recovery WAL (`ops_wal.json`, typed `WalPhase`)
- Optional MCP stdio JSON-RPC 2.0 server (`crates/blink-mcp`)

## Owning files
- `crates/blink-index-sqlite/src/lib.rs`
- `crates/blink-index-sqlite/src/parsers.rs`
- `crates/blink-index-sqlite/src/store.rs`
- `crates/blink-index-sqlite/src/types.rs`
- `crates/blink-mcp/src/main.rs`
- `blink/src/engine/mod.rs`
- `blink/src/engine/doc.rs`
- `blink/src/engine/types.rs`
- `blink/src/cli/doc.rs`
- `blink/src/adapters/doc_graph.rs`
- `blink/src/adapters/fallback.rs`
- `blink/src/adapters/graph.rs`
- `blink/src/adapters/maintenance.rs`
- `blink/src/adapters/ripgrep.rs`
- `blink/src/adapters/trail.rs`
- `blink/src/adapters/wal.rs`

## How to reach it
Invoke `blink --notebook <name> --json doc ...`, `blink --batch`, `blink reindex`, `blink doctor --verify`, or `blink ext mcp`.

## Driving it
```bash
cargo test -p blink-index-sqlite --test rebuild
cargo test -p blink --test differential
cargo test -p blink --test doc_cli
cargo test -p blink --test wal_model
cargo test -p blink --no-default-features
cargo test -p blink-mcp --test mcp_golden
```

## Invariants
- Deleting `index.sqlite` never causes data loss; `rebuild()` and incremental `refresh_file()` produce identical results, matching `--no-default-features` scans.
- `doc put`/`amend`/`supersede`/`retire` reject direct writes targeting `trails/`.
- Sealed notes (`sealed: true`, `plan_lock`, `plan_digest`) reject in-place `supersede` updates unless `--no-update-old` is passed.
- `wal_model.rs` exhaustive BFS proves all 5 `supersede` crash-recovery invariants.
- `blink-mcp` rejects path-based notebooks (across `arguments.notebook`, `BLINK_NOTEBOOK`, and `config.json`) unless `BLINK_MCP_ALLOW_PATH_NOTEBOOK=1`, and maps `CoreError` / typed index errors consistently with CLI.

## Gotchas
- `blink/src/cli/**` must NEVER import `blink_index_sqlite` or `rusqlite` (`scripts/check-architecture.js` fails).
- Updating `SCHEMA_VERSION` in `crates/blink-index-sqlite/src/store.rs` requires updating `docs/core-architecture.md` (checked by `scripts/audit-docs-and-pkg.js`).
