# AGENTS.md

Guidance for agents working in this repository.

## Essential Commands

- **Factory gate (run before committing)**: `npm run check` — runs `fmt:check`, `clippy` (workspace all-features + `blink --no-default-features`), `scripts/check-architecture.js`, Node tests, `cargo test --workspace`, and `cargo test -p blink --no-default-features`
- **Audit routine**: `npm run audit` (`--quick` skips `check` & release build) — runs docs/pkg/feature-map drift audit, live multi-notebook `doctor --verify`, `blink web` smoke, real PTY TUI journeys, and bench gate (`.agents/skills/blink-audit/SKILL.md`)
- **Build**: `cargo build --release --workspace` — release binary at `target/release/blink` (workspace default member is `blink`)
- **Test**: `cargo test --workspace` — workspace tests. `npm test` runs Node tests and then `cargo test --workspace`
- **Single Rust test**: `cargo test --lib -p blink cli::route` or `cargo test --test integration capture_and_recall`
- **Node tests**: `npm run test:node` (`test/resolve-binary.test.js`, `test/check-binaries.test.js`, `test/check-architecture.test.js`, `test/audit-docs-and-pkg.test.js`, `test/sdk.test.js`, `test/install-scripts.test.js`, `test/homebrew-formula.test.js`)
- **Pack smoke gate**: `npm run check:pack` (`scripts/smoke-pack.js`) — verifies tarball contents and tests clean `--ignore-scripts` and default npm installs + ESM `import('@clype/blink')`
- **Lint & Format**: `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets --all-features -- -D warnings` (workspace lints deny `unwrap_used` in production code and raw `std::fs::write` via `clippy.toml`; `deny.toml` audits licenses/sources)
- **Bench gate**: `npm run check:bench` (after release build) or `BLINK_HOME=$(mktemp -d) cargo run --release -- bench`
- **Run**: `./target/release/blink ++ "note text"` (`++` forces capture; a bare word searches)
- **Runtime verification & trace**: `blink doctor --verify [--json]` verifies duplicate IDs, UTF-8 readability, pending/corrupt WAL entries, read-only SQLite index drift, and cache permissions (exits `1` on failures). `BLINK_TRACE=1` emits structured JSONL timings (`lock.acquire`, `index.sync`, `index.rebuild`, `index.fallback`, `wal.*`) to `stderr`.

## Workspace

Blink is a Rust CLI. Markdown files are the source of truth. The published package is `@clype/blink` on npm (single package, OIDC trusted publishing from `release.yml`).

```
crates/blink-core/          # Markdown kernel: capture, read, find, CAS mutate, paths, locking
crates/blink-index-sqlite/  # Derived SQLite FTS5 + graph index (disposable)
crates/blink-mcp/           # Optional MCP stdio JSON-RPC 2.0 server (`blink ext mcp`; not in default-members)
blink/                      # Adapters, Blink facade, CLI, REPL
bin/blink                   # Dev shell launcher (packaged binary, then target/release, then target/debug)
bin/blink.js                # npm bin shim; works cleanly with zero install scripts and npx
```

Do not add crate dependencies for CLI quoting or editor launching. `tempfile` is already a dependency of `blink`.

## Architecture

### `blink-core`

Four ports on `MarkdownSubstrate`: capture/append, read, find, and basic CAS mutation. No SQLite, no CLI, no user I/O. Includes refinement types (`domain.rs`: `ContentRev`, `NotebookName`, `NotebookRelPath`, `StableId`, `DocId`) and `trace.rs`. Daily notes are `YYYY-MM-DD.md` bullets. Permanent notes are `notes/YYYYMMDDHHMM-<slug>.md`.

### `blink-index-sqlite`

Decomposed into `types.rs`, `parsers.rs`, `store.rs`, and `lib.rs`. Implements the derived index (`rebuild`, `refresh_file`, `verify_against`) and FTS find. Deleting `index.sqlite` is safe; `blink reindex` rebuilds it from Markdown.

### `blink`

- `src/engine/` — `Blink` facade (`mod.rs`, `doc.rs`, `types.rs`): `capture`, `recall`, `get`, `recent`, `doctor`, `doctor_verify`, `reindex`, structured doc/graph/trail/WAL ops, sessions, notes. No user I/O.
- `src/adapters/` — checkboxes, natural dates, sessions, graph, `doc_graph`, typed WAL state machine (`wal.rs`), ripgrep fallback, archive, maintenance.
- `src/cli/` — routing (`route.rs`), formatted output (`output.rs`), editor open (`open.rs`), block capture (`block.rs`), meet (`prompt.rs`), interactive composer (`composer.rs` + `composer/{render,scope,tty}.rs`), full-screen output layer (`screen.rs`) and REPL (`repl.rs` + `repl/{commands,editor,meeting,scope,state}.rs`).
- `src/web/` — local loopback browser companion (`mod.rs`, `http.rs`, `api.rs`, `security.rs`, `assets/`). No direct SQLite access; talks only to `Blink` facade.

Capture writes the file before any index work. The CLI calls `Blink`; it does not open SQLite itself.

## CLI routing

`resolve_route` in `blink/src/cli/route.rs`:

| Input | Action |
|---|---|
| `blink` on a TTY | interactive REPL, full screen (`--inline` or `BLINK_INLINE=1` to stay in the shell) |
| `blink + <words>` or `blink ++ <words>` | capture (`+` only when argv[0] is `+`) |
| `blink ? <words>` or `blink search <words>` | recall (`?` only when argv[0] is `?` or the text starts with `"? "`) |
| bare words | recall |
| one quoted or spaced argument | capture |
| `blink block` | `$VISUAL` / `$EDITOR`, or stdin when piped |
| `blink meet [title]` | line session; EOF saves a non-empty buffer |
| `blink open <query>` | top match in `$VISUAL` then `$EDITOR` (conflict-guarded writeback) |
| `blink web` / `blink serve` | foreground loopback browser companion (`--port <N>`, `--no-open`) |
| `todo` / `task` / `todos` / `tasks` | list, add, or `done` |
| `doc <op>` | structured document API: `put`, `get`, `amend`, `supersede`, `retire`, `list`, `search`, `links`, `graph`, `path`, `trail`, `notebooks`, `batch` |
| `--notebook <name\|path>` / `BLINK_NOTEBOOK` | target a named/hierarchical notebook (e.g. `project/repo`) or path |
| `--json` / `--batch` / `--` | structured JSON envelope (`doc`, `--batch`, `--where`/`--prefix` search), NDJSON batch stream, stop option parsing |
| `home`, `doctor`, `reindex`, `flush`, `ext` | store, diagnostics, index, fallback spool, external `blink-<name>` (forwards `--home`/`--notebook`) |

`+idea` as a single token is a search, not a capture. Editor commands are split in-process (`split_editor_command`) so `EDITOR="code --wait"` keeps its arguments. Blocking GUI flags are auto-added for `code`/`code-insiders`/`cursor`/`windsurf`/`zed`/`subl`/`kate`/`gvim`/`mvim`; unknown non-blocking editors fail cleanly rather than dropping temp-file edits unless a blocking flag or `BLINK_EDITOR_BLOCKS=1` is set. Line jump: `+N` for vi/vim/nvim/nano/hx/helix/emacs/emacsclient, `--goto path:line` for code/cursor/windsurf, `path:line` for zed/subl, and the path alone for anything else.

## Storage

`BLINK_HOME` overrides `~/blink`. `blink home <path>` persists a home (`--reset` clears it). Named or hierarchical notebooks (1..=4 segments like `project/<id>`) live under `notebooks/`, or can be mapped via `notebooks.json` / explicit path overrides (`--notebook` or `BLINK_NOTEBOOK`).

```
<BLINK_HOME>/
├── config.json                  # active_notebook (default "active"), archive_after_days
├── notebooks.json               # optional registered name -> path notebook mappings
├── inbox.db                     # fallback spool when a note cannot be written
├── notebooks/active/            # Markdown only: YYYY-MM-DD.md, notes/, trails/, archive/
└── state/recovery/              # meet crash buffers & editor CAS conflict backups

<BLINK_CACHE_DIR>/notebooks/<name>-<hash>/   # XDG_CACHE_HOME/blink or OS cache dir
├── .blink.lock                  # advisory notebook write lock
├── index.sqlite                 # derived FTS5 + graph index (+ WAL/SHM)
├── ops_wal.json                 # local crash-recovery WAL for multi-file doc operations
└── offsets/                     # *.offset sidecar line counters
```

## Packaging

`package.json` uses `"type": "module"`, exposes a zero-dependency ESM + TypeScript SDK (`sdk/index.js` + `sdk/index.d.ts` via `"exports"`/`"types"`), and keeps `"bin"` at `bin/blink.js` so one npm package still publishes every platform through OIDC. `files` includes `bin/blink.js`, `sdk/`, `scripts/launch-native.js`, `scripts/resolve-binary.js`, and `binaries/` (zero `postinstall` or install-time lifecycle scripts).

- `prepublishOnly` refuses to publish if a platform binary is missing (`scripts/check-binaries.js`).
- Pre-publish smoke gate (`scripts/smoke-pack.js`, `npm run check:pack`) packs the tarball, verifies file contents (and absence of `postinstall`), and installs into isolated prefixes (`--ignore-scripts` and default) to smoke-test both the CLI and ESM `import('@clype/blink')` before `npm publish`.
- GitHub Release asset names: `blink-macos-arm64`, `blink-macos-x86_64`, `blink-linux-x86_64`, `blink-windows-x86_64.exe`, plus `SHA256SUMS.txt`. `scripts/install.sh` and `scripts/install.ps1` verify SHA-256 digests before installing (fail closed unless `BLINK_SKIP_CHECKSUM=1`).
- Homebrew tap (`noodlemind/homebrew-tap`): `brew install noodlemind/tap/blink`. `scripts/render-homebrew-formula.js` renders `Formula/blink.rb` from `SHA256SUMS.txt`; `.github/workflows/release.yml` auto-updates `Formula/blink.rb` on `latest` releases when `secrets.HOMEBREW_TAP_DEPLOY_KEY` (or `secrets.HOMEBREW_TAP_TOKEN`) is set.
- Optional MCP server: `cargo build --release -p blink-mcp` builds `target/release/blink-mcp` (not bundled in the default npm package or release archive); place it alongside `blink` or on `PATH` to run `blink ext mcp`. By default `blink-mcp` only accepts validated notebook names (`notebooks/` or `notebooks.json`) unless `BLINK_MCP_ALLOW_PATH_NOTEBOOK=1` is set.

## Tests

Rust tests that touch the store must set `BLINK_HOME` to a temp directory. In addition to contract and integration tests (`contracts.rs`, `substrate_v2.rs`, `rebuild.rs`, `mcp_stdio.rs`, `integration.rs`, `doc_cli.rs`, `repl.rs`), the factory suite includes:

- **Property-based**: `crates/blink-core/tests/properties.rs` (YAML frontmatter round-trip/byte preservation & domain/path fuzzing) and `blink/tests/route_properties.rs` (CLI flag/routing fuzzing).
- **Differential**: `blink/tests/differential.rs` (incremental vs full rebuild equivalence + SQLite vs Markdown fallback parity across `--no-default-features`).
- **Golden contracts**: `blink/tests/golden_contracts.rs` (`blink/tests/snapshots/*.json`) and `crates/blink-mcp/tests/mcp_golden.rs` (`crates/blink-mcp/tests/snapshots/*.json`; update intentionally with `UPDATE_SNAPSHOTS=1`).
- **Formal & crash recovery**: `blink/tests/wal_model.rs` (exhaustive BFS model checker for `supersede` WAL invariants), `blink/tests/composer_state_model.rs` (BFS TUI state model), `blink/tests/web_model.rs` (BFS web companion model) + `blink/tests/web_server.rs`, and crash-point fault-injection tests in `blink/src/engine/doc.rs`.

Node tests live in `test/` and load helpers from `scripts/` (`scripts/check-architecture.js` validates workspace crate dependency rules cleanly) with zero install-time lifecycle scripts.
