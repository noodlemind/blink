# AGENTS.md

Guidance for agents working in this repository.

## Essential Commands

- **Build**: `cargo build --release` — release binary at `target/release/blink` (workspace default member is `blink`)
- **Test**: `cargo test --all` — workspace tests. `npm test` runs the Node launcher tests and then `cargo test --all`
- **Single Rust test**: `cargo test --lib -p blink cli::route` or `cargo test --test integration capture_and_recall`
- **Node tests**: `node --test test/resolve-binary.test.js test/check-binaries.test.js`
- **Lint**: `cargo clippy --all-targets --all-features -- -D warnings`
- **Bench**: `BLINK_HOME=$(mktemp -d) cargo run --release -- bench`
- **Run**: `./target/release/blink ++ "note text"` (`++` forces capture; a bare word searches)

## Workspace

Blink is a Rust CLI. Markdown files are the source of truth. The published package is `@clype/blink` on npm (single package, OIDC trusted publishing from `release.yml`).

```
crates/blink-core/          # Markdown kernel: capture, read, find, CAS mutate, paths, locking
crates/blink-index-sqlite/  # Derived SQLite FTS5 + graph index (disposable)
crates/blink-mcp/           # Optional MCP stdio JSON-RPC 2.0 server (`blink ext mcp`; not in default-members)
blink/                      # Adapters, Blink facade, CLI, REPL
bin/blink                   # Dev shell launcher (packaged binary, then target/release, then target/debug)
bin/blink.js                # npm bin shim; always works with --ignore-scripts and npx
scripts/link-native.js      # postinstall: Unix symlink swap when installed under node_modules
```

Do not add crate dependencies for CLI quoting or editor launching. `tempfile` is already a dependency of `blink`.

## Architecture

### `blink-core`

Four ports on `MarkdownSubstrate`: capture/append, read, find, and basic CAS mutation. No SQLite, no CLI, no user I/O. Daily notes are `YYYY-MM-DD.md` bullets. Permanent notes are `notes/YYYYMMDDHHMM-<slug>.md`.

### `blink-index-sqlite`

Implements the derived index (`rebuild`, `refresh_file`) and FTS find. Deleting `index.sqlite` is safe; `blink reindex` rebuilds it from Markdown.

### `blink`

- `src/engine/` — `Blink` facade: `capture`, `recall`, `get`, `recent`, `doctor`, `reindex`, sessions, notes. No user I/O.
- `src/adapters/` — checkboxes, natural dates, sessions, graph, ripgrep fallback, archive, maintenance.
- `src/cli/` — routing (`route.rs`), formatted output (`output.rs`), editor open (`open.rs`), block capture (`block.rs`), meet (`prompt.rs`), interactive composer and REPL.

Capture writes the file before any index work. The CLI calls `Blink`; it does not open SQLite itself.

## CLI routing

`resolve_route` in `blink/src/cli/route.rs`:

| Input | Action |
|---|---|
| `blink` on a TTY | interactive REPL |
| `blink + <words>` or `blink ++ <words>` | capture (`+` only when argv[0] is `+`) |
| `blink ? <words>` or `blink search <words>` | recall (`?` only when argv[0] is `?` or the text starts with `"? "`) |
| bare words | recall |
| one quoted or spaced argument | capture |
| `blink block` | `$VISUAL` / `$EDITOR`, or stdin when piped |
| `blink meet [title]` | line session; EOF saves a non-empty buffer |
| `blink open <query>` | top match in `$VISUAL` then `$EDITOR` (conflict-guarded writeback) |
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

`package.json` `"bin"` stays `bin/blink.js` so one npm package still publishes every platform through OIDC. `files` includes `scripts/link-native.js` and `binaries/`.

- `prepublishOnly` refuses to publish if a platform binary is missing (`scripts/check-binaries.js`).
- `postinstall` runs `scripts/link-native.js`. It no-ops in this repo. Under `node_modules` on Unix it replaces the npm shim (`$npm_config_prefix/bin/blink`, `node_modules/.bin/blink`, or the `blink` next to `node`) with a symlink to `binaries/<platform>-<arch>/blink` when that shim points at `bin/blink.js`. Failures are swallowed and the install exits 0.
- GitHub Release asset names: `blink-macos-arm64`, `blink-macos-x86_64`, `blink-linux-x86_64`, `blink-windows-x86_64.exe`. `scripts/install.sh` and `scripts/install.ps1` install those directly.
- Optional MCP server: `cargo build --release -p blink-mcp` builds `target/release/blink-mcp` (not bundled in the default npm package or release archive); place it alongside `blink` or on `PATH` to run `blink ext mcp`. By default `blink-mcp` only accepts validated notebook names (`notebooks/` or `notebooks.json`) unless `BLINK_MCP_ALLOW_PATH_NOTEBOOK=1` is set.

## Tests

Rust tests that touch the store must set `BLINK_HOME` to a temp directory. Node tests live in `test/` and load helpers from `scripts/` without running a postinstall against this checkout.
