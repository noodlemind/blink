# Blink

Blink is a fast, local-first plain-text outliner, notebook, and structured Markdown store in your terminal — built in **Rust** for sub-millisecond capture, offline BM25 + graph retrieval, and natural inline editing.

## Install

### Homebrew (macOS & Linux, no Node.js required)

```bash
brew install noodlemind/tap/blink
blink
```

### npm (macOS, Linux, Windows; Node.js 18+)

Blink ships prebuilt native binaries for macOS (`arm64` and `x86_64`), Linux (`x86_64`), and Windows (`x86_64`) — no Rust toolchain required.

```bash
npm install -g @clype/blink
blink
```

Or run one-off without installing globally:

```bash
npx @clype/blink "quick note"
```

- Zero install scripts (`npx` and `npm install -g` launch transparently through `bin/blink.js` with no `postinstall` hook); standalone direct native binaries can also be installed via `scripts/install.sh` / `scripts/install.ps1`.
- Windows binaries statically link the runtime (no Visual C++ Redistributable required).

## Quick Start

```bash
blink                                  # open your notebook full screen
blink "deploy pipeline tomorrow"       # one-shot quick note capture
echo "multi-line idea" | blink         # capture from stdin
blink todo "review PR next week #p1"   # add a scheduled task
blink search billing postgres          # finds notes with all these words, in any order
blink web                              # open local browser companion UI (alias: serve)
blink meet "Sprint Sync"               # start a meeting capture session
blink open "Sprint Sync"               # open top match in $VISUAL / $EDITOR
blink home ~/Documents/blink           # configure where notes are stored
```

```bash
blink help advanced                    # reindex, doctor, bench, extensions
```

## Interactive Terminal UI (`blink`)

Run `blink` in a terminal. It opens full screen on today: your entries, tasks due today, unfinished tasks from earlier days, and recent notes when today is still empty. The input line stays at the bottom; views replace each other above it.

- **Scroll** with `PgUp` / `PgDn` or the mouse wheel. To select text with the mouse, hold `Option` (iTerm2), `Fn` (Terminal.app), or `Shift` (most others).
- **Prefer it in your shell?** `blink --inline`, or `export BLINK_INLINE=1` to make that the default. Output then stays in your terminal's own scrollback.

Then start typing:

- **Just type** — captures a timestamped note (with live natural-date recognition) into your active focus (`Today`, `[[Page]]`, zoomed block, or `/meet`), or searches live with `?` (or `Ctrl+R`). Misspelled searches fall back to the closest words in your notes.
- **`/page [name]`** — live auto-suggest picker for existing pages (with `Tab` completion and `Enter` to open or create).
- **`/today [all]`** — jump to Today's full entries and scheduled/carryover tasks (shows up to 10 carryover items by default; `/today all` shows every carryover task without truncation).
- **`/nb` (or `/notebooks`, `/settings`)** — settings & multi-notebook dashboard showing your home directory, cache path, active notebook, indexed entry count, and every available notebook; filter, create, or switch notebooks live with `/nb <name>`.
- **`↑` on an empty prompt** — Slack-style inline edit of your last note, task, page line, or meeting line (`Enter` saves, `Esc` cancels, `Ctrl+P` / `Ctrl+N` recalls command history).
- **`Tab` / `Shift+Tab` on an empty prompt** — nest bullets under the last entry or step back out (`Shift+Enter` or trailing `\` creates multi-line nested blocks).
- **`Esc Esc` or `/undo` / `/redo`** — uniform undo and redo across daily notes, pages, and `/meet` sessions.
- **`/connect [[Page]]` or `/connect #[Tag]`** — attach a page link or multi-word tag to your last capture (or `/connect u1` to link an unlinked mention).
- **`/web`** — open the current notebook in your browser; it stays available until you quit Blink.
- **`Ctrl+G`** — hand off the current draft or focused page to `$VISUAL` / `$EDITOR`.

## Links, Tags, Priorities & Natural Dates

- **Pages (`[[Page Name]]`)**: `[[Page Name]]` opens or creates a Zettel page in `notes/`. Autocomplete triggers as soon as you type `[[`.
- **Tags (`#tag` or `#[Multi Word]`)**: unified with `[[wikilinks]]` in the graph, so searching `#api` finds both `#api` and `[[API]]`.
- **Mentions (`@Name` or `@[Full Name]`)**: reference people or dates (`@tomorrow`).
- **Priorities (`#p1`, `#p2`, `#p3`)**: boost tasks inline (`[] Fix auth bug #p1 tomorrow`).
- **Natural dates & recurrence** (live preview while typing — press `Esc` before `Enter` to keep any phrase literal):
  - `today`, `tomorrow`, `yesterday`, `+3d`, `+1w`
  - `next week`, `in a week`, `end of week` (`eow`), `this weekend`, `next weekend`
  - `next month`, `in a month`, `in 2 months`, `Dec 10`, `2026-12-20`
  - `Monday`, `this Friday`, `next Friday`
  - Recurring tasks: `daily`, `every weekday`, `every Monday at 9am`, `weekly`, `monthly`

## Tasks and Todos

Tasks are standard Markdown checkboxes stored in your daily files and meeting notes (`task`, `tasks`, `todo`, and `todos` are aliases):

```bash
blink todo "buy milk"                   # - [ ] buy milk
blink task "review PR next week #p1"    # shorthand with scheduling & priority
blink tasks                             # list open tasks
blink tasks --verbose                   # include permanent #refs
blink todo done "buy milk"              # complete matching task
blink task done "#a1b2c3"               # complete exact task by ref
blink todo --days 90                    # search a wider date window
```

Inside the interactive `/tasks` view: `Space`/`Enter` toggles completion, `Tab`/`Shift+Tab` adjusts `#p1..#p3`, `Ctrl+R` reschedules, `Ctrl+E` edits inline, `Shift+↑↓` reorders, and `Ctrl+T` toggles completed tasks.

## Storage, Cloud Sync & Git Safety

By default, Blink stores plain Markdown notes in `~/blink`. Override the home directory permanently or per command (`~` expansion is supported):

```bash
blink home ~/Documents/blink            # persist new home directory
blink home                              # show current home & source
blink home --reset                      # clear saved home override
export BLINK_HOME="~/OneDrive/blink"    # environment override
blink --home /tmp/scratch-notes "idea"  # one-off override
```

```text
<BLINK_HOME>/notebooks/active/
├── 2026-12-10.md            # daily notes & tasks
├── notes/                   # permanent Zettelkasten & structured pages
├── trails/                  # append-only event/activity notes
└── archive/                 # rotated older daily Markdown files
```

Derived and lock files (`.blink.lock`, `index.sqlite` + WAL/SHM, `ops_wal.json`, and `offsets/*.offset`) live in a machine-local cache directory (`BLINK_CACHE_DIR`, `XDG_CACHE_HOME/blink`, or the OS cache dir) keyed per canonical notebook path. Your notebook directories contain only `.md` files and can live safely inside Git repositories, OneDrive, Dropbox, or iCloud Drive without lock or SQLite sync corruption.

## Multi-Notebook & Structured Document API (`blink doc`)

Target named/hierarchical notebooks (`--notebook <name|path>` or `BLINK_NOTEBOOK`) or register external paths in `notebooks.json`, and automate Markdown workflows through `blink doc` with arbitrary YAML frontmatter queries, SHA-256 CAS revisions (`--expect-rev`), append-only `trails/`, and deterministic `--json` / `--batch` NDJSON output:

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

## Programmatic Node / TypeScript SDK

`@clype/blink` exports a zero-dependency native ESM + TypeScript client (`sdk/index.js`, `sdk/index.d.ts`) backed directly by the bundled native binary:

```js
import { createClient } from '@clype/blink';

const blink = createClient({ notebook: 'project/api' });

const put = await blink.doc.put('notes/auth.md', '---\nid: auth/jwt\ntitle: JWT Rotation\nkind: learning\nstatus: active\n---\n\nRotate every 24h.\n', { expectRev: 'none' });
const doc = await blink.doc.get('auth/jwt', { backlinks: true });
const hits = await blink.doc.search('rotation', { where: { kind: 'learning', status: 'active' } });
const report = await blink.doctor({ verify: true });
```

## Hotkeys & Scripting

Use quoted text or `blink ++ <words>` when calling Blink from global hotkey scripts without shell-escaping quotes:

```bash
blink "buy milk"
blink ++ buy milk
```

Quoted text is saved (`✓ saved`); unquoted words search. Wrap a search in quotes inside quotes to match an exact phrase: `blink search '"buy milk"'`.

**zsh** treats an unquoted `?` or `*` as a file pattern and stops with `no matches found` before Blink runs. To type them freely, add this to `~/.zshrc`:

```bash
alias blink='noglob blink'
```

## Local Browser Companion (`blink web`)

Prefer a visual view for browsing Today, triaging tasks, clicking `[[backlinks]]`, or demoing Blink alongside the terminal? Start the built-in local web companion (alias `blink serve`):

```bash
blink web                              # binds 127.0.0.1:4173 (or free port) and opens browser
blink web --port 8787 --no-open        # custom port without auto-opening a browser tab
blink --notebook work web              # target a specific notebook
```

`blink web` stays in the foreground until `Ctrl+C`, reads and writes the exact same Markdown store with CAS conflict protection, and mirrors captures made from the CLI or TUI live. Heavy external editing still defers cleanly to `$EDITOR` or opening the notebook folder directly.

## Performance & Diagnostics

Blink writes Markdown before touching the derived SQLite FTS5 index, achieving sub-millisecond capture/recall and ~4 ms CLI startup. Inspect health or run local benchmarks anytime:

```bash
blink doctor --verify        # check IDs, UTF-8, WAL, and index parity
blink reindex                # rebuild index.sqlite from Markdown
blink flush                  # replay fallback inbox.db entries
blink bench                  # run built-in capture/recall latency benchmark
```

## Troubleshooting

- **`@clype/blink` upgrade / missing binary**: run `npm uninstall -g @noodlemind/blink` (if migrating from older builds) and `npm install -g @clype/blink@latest`.
- **Restricted home directory**: set `blink home <writable-dir>` or `BLINK_HOME`.
- **Optional MCP server**: `blink-mcp` (for `blink ext mcp`) is built from source via `cargo build --release -p blink-mcp` and placed on `PATH`.
