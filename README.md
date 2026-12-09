# Blink

Blink is a fast, local-first plain-text outliner and notebook in your terminal — built in **Rust** for sub-20ms capture, offline BM25 + graph retrieval, and natural inline editing.

## Quick Start

```bash
blink                                  # open interactive notebook (›)
blink "deploy pipeline tomorrow"       # one-shot quick note capture
echo "multi-line idea" | blink         # capture from stdin
blink todo "review PR next week #p1"   # add a scheduled task
blink search kubernetes                # instant offline search
blink meet "Sprint Sync"               # start a meeting capture session
blink home ~/Documents/blink           # configure where notes are stored
```

```bash
blink help advanced                    # reindex, doctor, bench, extensions
```

## Install

Requires [Node.js](https://nodejs.org/) 18+ to install. Blink runs as a native binary with zero runtime dependencies.

```bash
npm install -g @clype/blink
blink
```

The package bundles prebuilt binaries for every supported platform (macOS Apple Silicon & Intel, Linux `x86_64`, Windows `x86_64`) — no Cargo/Rust installation, no postinstall script, and no separate download required. Windows binaries statically link the C runtime.

See [docs/install.md](docs/install.md) for `npx`, troubleshooting, and enterprise setup.

## Natural Interactive Mode (`blink`)

Just run `blink` and start typing:

- **Just type** — captures a timestamped note in Today's Markdown file, or searches if you start with `?` (or press `Ctrl+R`).
- **`↑` on an empty prompt** — Slack-style clean inline edit of your last note, task, page line, or meeting line (no internal `^ref` IDs exposed; `Enter` saves, `Esc` cancels, `Ctrl+P` / `Ctrl+N` recalls command history).
- **`Tab` / `Shift+Tab` on an empty prompt** — nest bullets right under the line you just captured, or step back out a level. Works everywhere: Today, `[[Pages]]`, zoomed branches, and `/meet`.
- **`Shift+Enter` (or trailing `\`)** — write multi-line nested child blocks before saving.
- **`Esc Esc` or `/undo` / `/redo`** — uniform undo and redo across daily notes, pages, and active `/meet` sessions.
- **`/` command palette** — lean menu of everyday commands (`/today`, `/day`, `/page`, `/search`, `/links`, `/todo`, `/done`, `/meet`, `/edit`, `/undo`, `/help`, `/quit`).
- **`/connect [[Page]]` or `/connect #[Tag]`** — attach a page link or multi-word tag to your just-captured note, URL, or meeting line (or convert unlinked mentions like `/connect u1` when viewing a `/page`).

## Links, Tags, Priorities & Natural Dates

- **Pages & links (`[[Page Name]]`)**: `[[Page Name]]` opens or creates a Zettel page in `notes/`. Autocomplete triggers as soon as you type `[[`.
- **Tags (`#tag` or `#[Multi Word]`)**: categorize notes and tasks cleanly. Inside Blink, `#tags` and `[[wikilinks]]` share the same unified graph, so searching `#api` finds both `#api` and `[[API]]`.
- **Mentions (`@Name` or `@[Full Name]`)**: reference people or dates (`@tomorrow`).
- **Priorities (`#p1`, `#p2`, `#p3`)**: boost important tasks directly inline (`[] Fix auth bug #p1 tomorrow`).
- **Natural dates & recurrence** (live preview in both capture and `↑` inline edit — press `Esc` before `Enter` to keep a phrase literal):
  - `today`, `tomorrow`, `yesterday`, `+3d`, `+1w`
  - `next week`, `in a week`, `end of week` (`eow`), `this weekend`, `next weekend`
  - `next month`, `in a month`, `in 2 months`, `Dec 10`, `2026-12-20`
  - `Monday`, `this Friday`, `next Friday`
  - Recurring tasks: `daily`, `every weekday`, `every Monday at 9am`, `weekly` / `every week`, `monthly` / `every month`

## Tasks and Todos

Tasks are ordinary Markdown checkboxes stored in your daily files and meeting notes:

```bash
blink todo "buy milk"                   # - [ ] buy milk
blink task "review PR next week #p1"    # shorthand with scheduling & priority
blink tasks                             # list open tasks
blink tasks --verbose                   # include permanent #refs
blink todo done "buy milk"              # complete matching task
blink task done "#a1b2c3"               # complete exact task by ref
blink todo --days 90                    # search a wider date window
```

`task`, `tasks`, `todo`, and `todos` are interchangeable. Completing a task flips `[ ]` to `[x]` in place without locking your notes into a proprietary format. Blink embeds a compact permanent identity at the end of task lines on disk, but hides it during normal listing, search, and inline editing.

## Storage & Enterprise Home Directory

By default, Blink stores notes in `~/blink`. If your machine or enterprise policy restricts writing to `~/blink`, point Blink anywhere writable:

```bash
blink home ~/Documents/blink            # persist new home directory
blink home                              # show current home & source
blink home --reset                      # clear saved home override
blink --home /tmp/scratch-notes "idea"  # one-off override
```

`BLINK_HOME` also overrides the default directory and supports `~` expansion (`export BLINK_HOME="~/OneDrive/blink"`). Inside the interactive REPL, `/home <path>` switches stores live.

```text
<BLINK_HOME>/notebooks/active/
├── 2026-12-05.md            # plain Markdown daily notes & tasks
├── notes/                   # permanent Zettelkasten pages
├── trails/                  # immutable append-only event/activity notes
└── archive/                 # rotated older daily Markdown files
```

Derived and lock files (`.blink.lock`, `index.sqlite` + WAL/SHM, `ops_wal.json`, and `offsets/*.offset`) are stored in a machine-local cache directory (`BLINK_CACHE_DIR`, `XDG_CACHE_HOME/blink`, or the OS cache directory) keyed per notebook path, so notebooks can live safely inside OneDrive/Dropbox/iCloud folders or git repositories containing only `.md` files.

## Multi-Notebook & Structured Document API (`blink doc`)

Blink supports named/hierarchical notebooks (`--notebook <name|path>` or `BLINK_NOTEBOOK`) and a resource-oriented `blink doc` command family with arbitrary YAML frontmatter querying, CAS revisions (`rev` SHA-256 + `--expect-rev`), conflict-free append-only `trails/`, and deterministic `--json` / `--batch` NDJSON automation:

```bash
blink --notebook project/api --json doc put notes/auth.md --expect-rev none < auth.md
blink --notebook project/api --json doc get auth/jwt --backlinks
blink --notebook project/api --json doc amend auth/jwt --expect-rev <rev> --set status=active --add tags=security
blink --notebook project/api --json doc search "rotation" --where kind=learning --where status=active --prefix notes/
blink --notebook project/api --json doc list --where status=active --limit 20
blink --notebook project/api --json doc links auth/jwt --depth 2 --direction out --kind fm:*
blink --notebook project/api --json doc graph auth/jwt --depth 2 --format mermaid
blink --notebook project/api --json doc graph --orphans --dangling --cycles
blink --notebook project/api --json doc path auth/jwt auth/v2 --direction out
blink --notebook project/api --json doc supersede auth/jwt --expect-rev <rev> --to notes/auth-v2.md --op-id <id> < v2.md
blink --notebook project/api --json doc retire auth/jwt --expect-rev <rev> --reason "obsolete"
echo "verified rollout" | blink --notebook project/api --json doc trail append auth/jwt --op review --actor cli
blink --notebook project/api --json doc trail show auth/jwt
blink --notebook project/api --json doc notebooks
blink --batch < ops.ndjson
```

## Principles

- **Capture first** — plain Markdown files are always the source of truth; writes succeed even if the derived index needs a rebuild.
- **Local-first** — fast offline BM25 + graph search with no cloud dependency or AI key required.
- **Accessible terminal UI** — normal scrollback buffer, OSC 133 prompt boundaries, automatic `NO_COLOR` support with plain-text status labels, and piped non-interactive execution (`--json` supported on CLI commands).

## Hotkeys & Scripting

Use quoted text or `blink ++ <words>` when calling Blink from global hotkey scripts without shell-escaping quotes:

```bash
blink "buy milk"
blink ++ buy milk
```

See `platform/mac/blink.scpt` and `platform/win/blink-hotkey.ps1`.

## Build from Source (Developers)

Requires [Rust](https://rustup.rs):

```bash
git clone https://github.com/noodlemind/blink.git
cd blink
cargo build --release
cargo test --all
cargo clippy --all-targets --all-features -- -D warnings
```

`target/release/blink` is picked up automatically by `bin/blink.js` when running inside the repository.

## Architecture

```text
crates/
├── blink-core/          # Thin Markdown kernel (capture, read, find, CAS mutate, paths)
├── blink-index-sqlite/  # Derived SQLite FTS5 + graph index (disposable & rebuildable)
└── blink-mcp/           # Optional MCP stdio server binary (`cargo build --release -p blink-mcp`)
blink/src/
├── engine/              # App facade composing kernel + adapters + derived index
├── adapters/            # Checkboxes, natural dates/recurrence, sessions, graph, ripgrep
└── cli/                 # Routing, interactive composer, REPL, JSON/text formatting
```

The CLI layer never touches files or SQLite directly — it calls `Blink` engine methods backed by `blink-core`. The optional `blink-mcp` binary is not bundled in the default `@clype/blink` npm package; build it from source (`cargo build --release -p blink-mcp`) and place it alongside `blink` or on `PATH` to invoke `blink ext mcp`.

## Migrate from Blink v0.2 (Node)

Existing `~/blink/` daily files and `index.sqlite` remain compatible. See [docs/migration.md](docs/migration.md).

```bash
npm uninstall -g @noodlemind/blink
npm install -g @clype/blink
blink doctor
blink reindex
```

## Performance

See [docs/performance.md](docs/performance.md) and [docs/blink-speed-report.md](docs/blink-speed-report.md). Run `blink bench` after building.
