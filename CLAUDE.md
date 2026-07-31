# CLAUDE.md

This file provides guidance when working with code in this repository.

## Essential Commands

- **Build**: `cargo build --release`
- **Test**: `cargo test --all`
- **Single test**: `cargo test --test integration capture_and_recall`
- **Bench**: `BLINK_HOME=$(mktemp -d) cargo run --release -- bench`
- **Run**: `./target/release/blink ++ "note text"`

## Project Architecture

Blink is a Rust CLI for capture-first note-taking. The codebase has two layers:

### Core engine (`blink/src/engine/`)
- `Blink` facade — `capture()`, `recall()`, `get()`, `recent()`, `doctor()`, `reindex()`
- No user I/O; returns structured types (`NoteRef`, `SearchResult`, `DoctorReport`)

### CLI layer (`blink/src/cli/`)
- Smart routing (`route.rs`), formatted output (`output.rs`), interactive modes (`prompt.rs`)
- Delegates all operations to `Blink`

### Internal modules (engine-only)
- `capture/` — daily file append, fallback spool
- `index/` — SQLite FTS5, async index queue
- `retrieval/` — BM25 search, ripgrep fallback
- `storage/` — paths, config, daily files, file locking

## File Layout

```
~/blink/
├── notebooks/active/     # daily YYYY-MM-DD.md files
├── config.json           # optional (active_notebook, archive_after_days)
└── state/recovery/       # meet session crash buffers
```

## Key Invariants

1. File write before index — capture never opens SQLite
2. Markdown is source of truth; `index.sqlite` is derived
3. `BLINK_HOME` overrides `~/blink` for tests and custom installs

## CI

- `.github/workflows/rust-ci.yml` — test, build, bench smoke
- `.github/workflows/release.yml` — release-please on `main`: merge the "chore: release X.Y.Z" PR to tag, build cross-platform binaries, and publish `@clype/blink` to npm
- `.github/workflows/pr-title-lint.yml` — enforces conventional PR titles (drive release-please versioning)
