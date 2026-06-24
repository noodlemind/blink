# Blink

Blink is a capture-first CLI for fast plain-text notes — built in **Rust** for sub-20ms capture.

## One interface

```bash
blink <words>     # save a thought (++ prefix), or find one
blink             # keep writing (interactive ›)
blink block       # write more than one line
blink meet        # capture a session
```

```bash
blink help advanced   # reindex, doctor, bench
```

## Principles

- **Capture first** — file write before index; notes survive index failures
- **Local-first** — markdown in `~/blink`, BM25 search offline, no AI required
- **Zero setup** — first capture creates `~/blink/notebooks/active/`
- **Ambient** — `✓` or silence on capture; content-only search results

## Storage

`BLINK_HOME` overrides `~/blink`.

```text
~/blink/notebooks/active/
├── 2026-06-24.md
├── 2026-06-24.md.offset   # sidecar line counter (internal)
├── index.sqlite           # derived FTS5 index
└── index.queue            # async index spool
```

## Hotkeys

Use explicit capture for hotkeys:

```bash
blink ++ buy milk
```

See `platform/mac/blink.scpt` and `platform/win/blink-hotkey.ps1`.

## Build

```bash
cargo build --release
./target/release/blink ++ hello world
./target/release/blink kubernetes
```

Or `./bin/blink` after building.

## Install from release

Download a prebuilt binary from [GitHub Releases](https://github.com/noodlemind/blink/releases) (tag `v*`), or build from source with `cargo install --path blink`.

## Architecture

```
blink/src/
├── engine/          # Core — capture, recall, maintenance (no user I/O)
│   └── Blink        # Facade used by CLI, tests, and future bindings
├── cli/             # User interaction — routing, prompts, editor, output
├── capture/         # Internal storage writers (used by engine)
├── index/           # Internal FTS5 index (used by engine)
├── retrieval/       # Internal search helpers (used by engine)
└── storage/         # Paths, config, daily files (used by engine)
```

The CLI layer never writes files or queries SQLite directly — it calls `Blink::capture()`, `Blink::recall()`, etc.

Agent-friendly output: pass `--json` on any command.

## Migrate from Blink v0.2 (Node)

Existing `~/blink/` daily files and `index.sqlite` are compatible. See [docs/migration.md](docs/migration.md).

```bash
blink doctor
blink reindex
```

## Performance

See [docs/performance.md](docs/performance.md) and [docs/blink-speed-report.md](docs/blink-speed-report.md). Run `blink bench` after building.
