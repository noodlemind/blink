# Blink Core Architecture

## Workspace Crates & Dependency Boundaries

```text
crates/blink-core/          # Markdown kernel: capture, read, find, CAS mutate, paths, locking (no SQLite/CLI)
crates/blink-index-sqlite/  # Derived SQLite FTS5 + graph index (types, parsers, store, lib)
crates/blink-mcp/           # Optional MCP stdio JSON-RPC 2.0 server (`blink ext mcp`)
blink/                      # Engine facade, domain adapters, CLI/TUI composer & REPL
```

Architecture rules enforced by `scripts/check-architecture.js`:
- `blink-core` has zero SQLite, JSON, or CLI dependencies.
- `blink-index-sqlite` reads Markdown only through `blink-core` (`ReadPort` + parsers), never bypassing kernel invariants.
- `blink/src/cli/**` and `blink/src/web/**` talk only to `Blink` facade and core types — never `blink_index_sqlite` or `rusqlite`.

---

## Kernel Primitives (`crates/blink-core`)

`MarkdownSubstrate` implements four ports in `crates/blink-core/src/ports.rs`:

1. **`CapturePort::capture`**: Normalizes line endings, acquires notebook advisory lock in cache dir, appends to `YYYY-MM-DD.md` (`Today` / `Date`), nests under `parent_line` (`UnderBlock`), or appends to `notes/<file>.md` (`Note`). Updates `.offset` sidecars in cache dir; never touches SQLite.
2. **`ReadPort::{read, list_files}`**: Reads by `DocId`, `LineRange`, or `File` with symlink-safe path containment (`fs_safe.rs`, 16 MiB cap), and lists daily files or permanent notes newest-first.
3. **`FindPort::find`**: Fallback pure-Markdown scan (`Text` boolean query / `Recent { days }`) with deterministic `docid`s.
4. **`MutatePort::mutate`**: Atomic CAS file mutations (`ReplaceLine`, `ReplaceLineRange`, `ReplaceEntry`, `DeleteEntry`, `CreateNote`, `PutFile`, `AmendFile`) verifying `expect_rev` (64-hex SHA-256) and notebook-wide unique `stable_id`s.

Domain refinement types live in `crates/blink-core/src/domain.rs` (`ContentRev`, `NotebookName`, `NotebookRelPath`, `StableId`, `DocId`). Structured JSONL timing traces (`BLINK_TRACE=1`) emit via `crates/blink-core/src/trace.rs`.

---

## Storage & Machine-Local Cache

```text
<BLINK_HOME>/
├── config.json                  # active_notebook (default "active"), archive_after_days
├── notebooks.json               # optional name -> path registry mappings
├── inbox.db                     # fallback spool if notebook capture fails
├── notebooks/<name>/            # strictly Markdown (.md) only — safe for git / cloud sync
│   ├── YYYY-MM-DD.md
│   ├── notes/                   # permanent notes & structured docs
│   ├── trails/                  # append-only per-event trail notes (<target-hash>/<ts>-<rand>.md)
│   └── archive/
└── state/recovery/              # meet crash buffers & editor CAS conflict backups

<BLINK_CACHE_DIR>/notebooks/<name>-<hash>/   # BLINK_CACHE_DIR, XDG_CACHE_HOME/blink, or OS cache dir
├── .blink.lock                  # advisory write lock
├── index.sqlite                 # disposable FTS5 + graph index (+ WAL/SHM)
├── ops_wal.json                 # typed crash-recovery WAL for multi-file `supersede` ops
└── offsets/                     # *.offset line counters
```

---

## Derived SQLite Index (`crates/blink-index-sqlite`, `SCHEMA_VERSION = 9`)

Decomposed into `types.rs`, `parsers.rs`, `store.rs`, and `lib.rs`:
- **Tables**: `documents_fts`, `indexed_files`, `nodes` (`zettel`, `daily`, `virtual`), `links` (`wikilink`, `tag`), `files` (path, `rel_path`, `stable_id`, `rev`, title, body, `fm_text`, `fm_json`), `fm_scalar`, `edges` (`wikilink`, `tag`, `mention`, `fm:<key>`), and `files_fts` (`unicode61 remove_diacritics 2`).
- **Verification**: `SqliteIndex::verify_against` (invoked via `blink doctor --verify`) validates duplicate IDs, UTF-8 readability, pending/corrupt WAL state, read-only SQLite drift, and cache directory permissions.
- **No-SQLite build**: `blink` compiles and passes `--no-default-features` tests via Markdown fallback scans with matching query/filter semantics.

---

## Application Facade, Adapters & TUI (`blink/`)

- **`engine/` (`mod.rs`, `doc.rs`, `types.rs`)**: `Blink` facade composing `MarkdownSubstrate`, derived index, structured `doc` operations (with `supersede` WAL crash recovery and fault-injection tests), and diagnostics.
- **`adapters/`**: Checkboxes & permanent `^ref` IDs, natural-language date/recurrence parsing (`dates.rs`), meeting sessions, link/tag graph + `doc_graph`, ripgrep fallback, archive, maintenance, and typed `WalPhase` state machine (`wal.rs`).
- **`cli/`**: Argument routing (`route.rs`), interactive composer (`composer.rs` + `composer/{render,scope,tty}.rs`) with DEC Mode 2026 + OSC 133 rendering, the full-screen layer (`screen.rs`) that holds command output as the current view above a fixed input line (`--inline` writes straight to the terminal instead), REPL (`repl.rs` + `repl/{commands,editor,meeting,scope,state}.rs`) supporting `/page` live pickup, `/today [all]`, and `/nb` multi-notebook dashboard, plus `--json` / `--batch` doc automation (`doc.rs`).
- **`web/`**: Foreground loopback HTTP server & local browser companion (`mod.rs`, `http.rs`, `api.rs`, `security.rs`, `assets/`), guarded by per-session bearer/cookie auth, strict `Host`/`Origin`/`Sec-Fetch-Site` checks, and `web_model.rs` BFS invariants.
