# Blink Core Substrate & Architecture

## 1. Source Audit Findings (Before Refactor)

Inspecting the pre-refactor Rust codebase (`blink/src/`) identified the following structure and coupling points:

- **Workspace & crates**: Single `blink` crate depending on 60 unique normal crates, including unused `clap` and `thiserror`, plus `rusqlite` (`bundled` SQLite).
- **Public surface (`blink/src/lib.rs`)**: Exported `bench`, `cli`, `engine`, and `ENTRY_DELIMITER`, while `cli` and `bench` reached directly into private `crate::retrieval::checkbox` and `crate::index::*`.
- **Markdown / index coupling**:
  - `capture/append.rs` wrote `index.queue` entries on every capture and performed redundant directory creation and `Local::now()` calls.
  - `capture/append.rs` recorded `line_start` as 1 line off from `index/reindex.rs::parse_markdown_entries`, causing `docid` values to drift before vs after `reindex`.
  - `engine/recall.rs::get()` and `recent()` depended directly on `index.sqlite` and failed if no index existed.
  - `engine/checkbox.rs` called `index::reindex_file` directly and wrote warnings to `stderr`.
- **Pre-prompt critical path (`cli/app.rs` -> `cli/prompt.rs`)**:
  1. `Blink::new()` read and parsed `config.json` before inspecting `env::args()`.
  2. `run_prompt()` called `check_recovery()`, scanning `state/recovery/` twice and synchronously replaying every `.buf` file (with notebook lock + append + `index.queue` writes) before emitting the prompt.
  3. `writeln!(stdout, "\u{203a}")` printed a stray newline on the first prompt.
  4. Plain-text input in the REPL executed a SQLite `recall()` query on every line before falling back to capture.

---

## 2. Crate & Ports-and-Adapters Structure

```
crates/blink-core/          # Thin kernel substrate (zero optional features, zero SQLite/JSON/CLI)
crates/blink-index-sqlite/  # Derived SQLite FTS5 index adapter implementing DerivedIndex & FindPort
crates/blink-mcp/           # Optional MCP stdio JSON-RPC 2.0 server (`blink ext mcp`, separate binary)
blink/                      # Adapters (checkbox, fallback, session, ripgrep, archive) + Blink facade + CLI/REPL
```

### Four Kernel Primitives (`crates/blink-core/src/ports.rs`)

`blink-core` owns **only** four ports implemented by `MarkdownSubstrate`:

1. **Capture / Append (`CapturePort::capture`)**
   - **Input**: `CaptureRequest { text, mode: Timestamped | Raw, target: Today | UnderBlock { path, parent_line } | Note(path) }`.
   - **Behavior**: Normalizes `\r\n` -> `\n`, trims outer whitespace, acquires the notebook lock, initializes today's `YYYY-MM-DD.md` (`# YYYY-MM-DD\n\n`) if missing, formats daily notes as pure 2-space indented Markdown outliner bullets (no HTML comment delimiters) or nests children under `parent_line` for `/zoom`, and updates the size-validated `.offset` sidecar (`{byte_len}:{line_count}`). Never touches SQLite or queues.
   - **Output**: `CaptureRecord { id, docid, timestamp, filepath, line_start, line_end, note_text }` where `docid` matches `parse_entries`.
   - **Errors**: `CoreError::InvalidInput`, `CoreError::NotFound`, `CoreError::Io`.

2. **Read / Get (`ReadPort::read`, `ReadPort::list_files`)**
   - **Inputs**:
     - `ReadRequest { target: DocId(id) | LineRange { path, line_start, line_end } | File(path), context }`.
     - `list_files(days: Option<u32>)`: newest-first `.md` files (optionally restricted to `YYYY-MM-DD.md` within `days`).
   - **Output**: `ReadResult { docid, path, line_start, line_end, body }`.
   - **Errors**: `CoreError::InvalidInput` (empty `DocId`, `line_start == 0`, `line_start > line_end`, out-of-range line numbers, path escaping `notebook_dir`), `CoreError::NotFound`, `CoreError::Io`.

3. **Find / Search (`FindPort::find`)**
   - **Input**: `FindQuery { scope: Text(query) | Recent { days }, limit }`.
   - **Behavior**: Scans Markdown files directly via `parse_entries`. `Text` supports case-insensitive phrases, `OR`, and `-negation`. `Recent` returns entries newest-first within `days`. `limit == 0` or empty text queries return `Ok(vec![])`.
   - **Output**: `Vec<FindHit>` with deterministic `docid`.
   - **Errors**: `CoreError::Io`.

4. **Basic Mutation (`MutatePort::mutate`)**
   - **Scope**: Atomic compare-and-swap (CAS), notebook-scoped edits and note creation on Markdown files only:
     - `Mutation::ReplaceLine { path, line, expected, replacement }`: single-line CAS edit preserving LF/CRLF, trailing newline, and permissions.
     - `Mutation::ReplaceEntry { docid, expected_body, new_body }`: entry-body CAS edit returning `new_docid`.
     - `Mutation::DeleteEntry { docid, expected_body }`: entry CAS removal (`new_docid: None`).
     - `Mutation::CreateNote { title, body, tags, aliases }`: creates `notes/YYYYMMDDHHMM-<slug>.md` with YAML frontmatter atomically.
   - **Exclusions**: Graph/backlink indexing, unlinked reference detection, checkbox parsing/`^ref` migration, meeting formatting, and tag logic are excluded and composed outside `blink-core` in adapters.
   - **Errors**: `CoreError::InvalidInput`, `CoreError::NotFound`, `CoreError::Conflict` (CAS mismatch), `CoreError::Io`.

---

## 3. Markdown as Single Source of Truth & Derived Graph/Index

- Daily files (`YYYY-MM-DD.md`) use pure 2-space indented Markdown outliner bullets; permanent Zettels live at `notes/YYYYMMDDHHMM-<slug>.md` with YAML frontmatter (`id`, `title`, `created`, `aliases`, `tags`).
- `blink-index-sqlite` implements `blink_core::DerivedIndex` (`rebuild`, `refresh_file`, `is_available`, `entry_count`) and `SqliteFindAdapter` (`FindPort`) using **only** `ReadPort` + `blink_core::markdown::{parse_entries, parse_blocks, extract_links, parse_frontmatter}`.
- `index.sqlite` (`SCHEMA_VERSION = 4`) derives `documents_fts`, `indexed_files`, `nodes` (`zettel`, `daily`, `virtual`), and `links` (`wikilink`, `tag` with parent breadcrumb context).
- Deleting or corrupting `index.sqlite` is safe and self-healing: `rebuild()` drops/recreates both FTS5 and the backlink graph strictly from Markdown files on disk.

---

## 4. First-Class Open-Right Rail REPL & Startup Critical Path

- `cli/app.rs` parses CLI arguments and checks TTY state before instantiating `Blink`, so `--help`, `--version`, `ext`, and REPL startup perform zero `config.json` reads before needed.
- `cli/composer.rs` + `cli/repl.rs` render the Open-Right Rail Card (`╭─ / ▎ / ╰─`) immediately via DEC Mode 2026 + OSC 133 before lazily initializing `Blink` on the first engine-requiring command or history/autocomplete callback.
- Recovery replay (`check_recovery()`) runs only via `/recover` (and `blink doctor`), keeping startup off disk.
- Plain text captures immediately into the current focus (`Today`, `Zoom` nested parent, or `Node` Zettel); `Tab`/`Shift+Tab` indents/outdents nested bullets; `?` / `Ctrl+R` runs live incremental search; `[[` opens live node/Zettel completion; `/` provides Fish-style ghost completion + picker (`/open`, `/today`, `/zoom`, `/note`, `/promote`, `/link`, `/backlinks`, `/nodes`, `/search`, `/get`, `/recent`, `/edit`, `/delete`, `/undo`, `/todo`, `/done`, `/meet`, `/reindex`, `/recover`, `/ext`, `/help`, `/quit`); `Ctrl+G` hands off to `$EDITOR`; `Esc Esc` undoes the last capture back into the composer.

---

## 5. Before / After Measurements & Extensibility Recommendation

### Before vs After (Measured via `bench/measure.py`)

| Metric | Before (`0d49e0c`) | After (default: `sqlite-index,bench`) | After (thin: `--no-default-features`) |
|--------|--------------------|---------------------------------------|--------------------------------------|
| Release binary size (`target/release/blink`) | `2,482,400` bytes | `2,846,560` bytes | `819,152` bytes (milestone 0 thin baseline) |
| Unique normal crate count (`blink`) | `60` | `50` | `39` (`blink-core`: `22`) |
| In-process capture (`bench`, P50 / P95) | `0.163 ms` / `0.178 ms` | `0.101 ms` / `0.134 ms` (-38.0% P50) | n/a (`bench` disabled) |
| CLI E2E capture (`blink ++`, P50 / P95) | `4.643 ms` / `5.532 ms` | `4.406 ms` / `5.236 ms` (-5.1% P50) | — |
| Cold CLI startup (`blink help`, P50) | `4.223 ms` | `3.460 ms` (-18.1%) | — |
| Interactive PTY startup — clean home (P50 / P95) | `10.658 ms` / `11.447 ms` | `10.200 ms` / `10.832 ms` (-4.3% P50) | — |
| Interactive PTY startup — 5 `.buf` recovery files (P50 / P95) | `12.388 ms` / `12.999 ms` | `9.005 ms` / `9.942 ms` (-27.3% P50) | — |

External binary prototype (`blink-ext-stats`, depending only on `blink-core`):
- Release binary size (`target/release/examples/blink-ext-stats`): `436,048` bytes
- Warm invocation latency (`BLINK_HOME=...`, 17 measured runs): `4.371 ms` P50 (`99.13 ms` first cold macOS exec)

Note on `recall_p50_ms` in `blink bench`: before `0.243 ms` -> after `0.566 ms` (`0.708 ms` P95) because `SqliteIndex::open_synced()` checks `indexed_files` mtime/size metadata on every `recall()` to guarantee external Markdown edits are never stale, rather than reading a pre-opened `Store` handle. Note also that `cli_capture_e2e` and clean PTY startup include ~4-10 ms of fixed macOS process spawn + dyld + PTY allocation overhead.

### Extensibility Mechanisms Evaluated

| Mechanism | Characteristics Observed |
|-----------|--------------------------|
| **Workspace crates + Cargo feature flags** (implemented: `blink-core`, `blink-index-sqlite`, `--no-default-features`) | Zero runtime/IPC overhead; strict compile-time dependency boundary enforced by Cargo (`blink-core` has 22 normal crates total, zero SQLite/JSON/CLI); optional features (`sqlite-index`, `bench`) compile out cleanly into a minimal thin binary. |
| **External binaries (`blink ext <name>` -> `blink-<name>`)** (prototyped: `blink/examples/blink-ext-stats.rs`) | Keeps optional/heavy tools completely out of the core binary size and dependency graph, runs with `BLINK_HOME` & `BLINK_NOTEBOOK`, and lets extensions depend only on `blink-core`. Costs one process spawn per invocation. |
| **Dynamic loading (`libloading` / `cdylib`)** | Requires stabilizing a C ABI or plugin protocol across Rust compiler versions and platform loaders (`dlopen`/`LoadLibrary`), plus cross-platform npm binary packaging complexity (`@clype/blink`). |

**Recommendation**: Combine **workspace crates + Cargo feature flags** for tight in-process capabilities (like `sqlite-index`) with **external `blink-<name>` binaries** (via `blink ext` / `/ext`) for standalone or heavy optional extensions. This gives zero-overhead in-process speed where needed, strict dependency isolation in `blink-core`, and zero ABI/loader fragility across macOS, Linux, and Windows. Product decisions about which optional features should exist remain yours.

---

## 6. Structured Documents, YAML Frontmatter, Multi-Notebook & Local Cache (`SCHEMA_VERSION = 9`)

- **Machine-local cache (`crates/blink-core/src/paths.rs`)**: Per-notebook derived state (`.blink.lock`, `index.sqlite` + WAL/SHM, `ops_wal.json`, and `offsets/*.offset`) lives under `BLINK_CACHE_DIR` / `XDG_CACHE_HOME/blink` / OS cache directory keyed by canonical notebook path, leaving `<BLINK_HOME>/notebooks/<name>/` strictly Markdown-only for git and cloud sync.
- **Symlink-safe containment (`crates/blink-core/src/fs_safe.rs`)**: All reads, writes, and appends walk every path component inside `notebook_dir` via `symlink_metadata`, reject symlinks (`O_NOFOLLOW` + `(dev, ino)` parity + `nlink == 1` on Unix; `symlink_metadata` + `GetFileInformationByHandle` `nNumberOfLinks == 1` + reserved device / trailing-dot component rejection on Windows), enforce a 16 MiB read/append cap, flush temp files + parent directories (`fsync` on Unix, best-effort `FlushFileBuffers` on Windows), and compute full 64-hex SHA-256 content revisions (`rev`).
- **YAML 1.2 frontmatter (`crates/blink-core/src/frontmatter.rs`)**: Uses `yaml-rust2` (`Parser` event builder) to parse arbitrary custom frontmatter scalars, lists, tags, and nested structures while preserving exact non-canonical scalar spellings (`0123`, `0x10`, `0o17`, `+123`), with byte-0 delimiter validation and byte-preserving `PropOp` (`Set`, `AddToList`, `RemoveFromList`, `Unset`) frontmatter patching.
- **Document CAS & immutable trails**: `MutatePort` adds `PutFile` (verbatim byte write with `expect_rev` / `create_only`, fail-closed notebook-wide unique `stable_id` enforcement, and post-scan CAS re-check) and `AmendFile`. Append-only event/review trails are written as one-file-per-event Markdown files under `trails/<target-hash>/<ts>-<rand>.md` (and `doc put`/`amend`/`retire`/`supersede` reject direct writes into `trails/`) so they never modify sealed/digested notes or race on shared append files. Two-file `supersede` uses `<cache_dir>/ops_wal.json` for idempotent crash recovery (verifying `new_rev` on `NewWritten` recovery) and refuses in-place old-doc updates on `sealed: true` / `plan_lock` / `plan_digest` notes unless `--no-update-old` is passed.
- **SQLite index (`crates/blink-index-sqlite`, `SCHEMA_VERSION = 9`)**: Adds `files` (path, `rel_path`, `stable_id`, `rev`, title, body, `fm_text`, `fm_json`), `fm_scalar`, `edges` (`wikilink`, `tag`, `mention`, `fm:<key>` with resolved `dst_path`), and `files_fts` (`unicode61 remove_diacritics 2`) supporting `query_files`, `file_edges`, `resolve_stable_id`, and `superseded_by`, with FTS-parity token/phrase fallback scans when compiled with `--no-default-features`.
- **Multi-notebook & `blink doc` CLI (`blink/src/cli/doc.rs`)**: Adds `--notebook <name|path>` / `BLINK_NOTEBOOK`, `notebooks.json` registry mappings, `blink doc <put|get|amend|supersede|retire|list|search|links|graph|path|trail|notebooks|batch>`, filtered graph traversal (`--direction in|out|both`, `--kind`), hydrated subgraphs + Mermaid/DOT exports + hygiene (`--orphans`, `--dangling`, `--cycles`), shortest path (`doc path`), strict `--json` envelope output (`schema_version: 1`, `content_trust: "untrusted"` across `doc`, `--batch`, and `--where`/`--prefix` filtered search) with deterministic exit codes (`0`..`6`), `--batch` NDJSON streaming, and blocking conflict-safe `blink open` recovery writes.
