# Blink

Blink is a capture-first CLI for fast plain-text notes.

This branch keeps the original promise intact:

- capture should stay fast and low-friction
- Markdown files stay the source of truth
- retrieval is additive, not the center of the product

The current work adds SQLite-backed search and optional hybrid retrieval without turning Blink into a heavy note platform.

## What Ships Here

### Capture

- `blink "idea"` appends a quick note to today's file
- `blink` opens the interactive capture prompt when stdin/stdout are TTYs
- `blink block` captures a multiline note from `$EDITOR` or piped stdin
- `blink meet start "Title"` captures a meeting/session buffer
- `blink flush` drains the fallback queue if file writes previously failed

### Retrieval

- `blink search "query"` runs literal BM25 full-text search
- `blink query "query"` runs hybrid retrieval when embeddings exist
- `blink embed` generates embeddings for notes using the configured provider
- `blink reindex` rebuilds `index.sqlite` from Markdown files

## Product Direction

Blink is still optimized for "capture now, retrieve later":

- file writes happen before indexing
- indexing failures must not lose notes
- embeddings are explicit work via `blink embed`, not hidden background magic
- SQLite is a derived index that can always be rebuilt from Markdown

## Storage Layout

`BLINK_HOME` overrides the default root. Otherwise Blink uses `~/blink`.

```text
~/blink/
├── config.json
├── inbox.db
├── notebooks/
│   └── active/
│       ├── 2026-03-12.md
│       └── index.sqlite
├── state/
│   ├── history
│   ├── prompt-seen
│   └── recovery/
└── templates/
```

Notes live in Markdown daily files. Search state lives beside them in `index.sqlite`.

## Retrieval Model

Blink uses a deliberately small retrieval stack:

- BM25/FTS5 for default search
- sqlite-vec for vector similarity
- hybrid fusion for `blink query`

`blink search` stays the dependable literal path.
`blink query` is the richer retrieval path when a provider is configured and embeddings exist.

## AI Provider

The only provider in this branch is GitHub Copilot.

To use it:

1. Set `provider` to `"copilot"` in `config.json`.
2. Set `BLINK_COPILOT_CLIENT_ID` to your GitHub OAuth app client ID.
3. Run `blink embed` and complete device-flow auth.

If you do not configure a provider, Blink still works fully for capture and BM25 search.

## Development

This repo now uses `pnpm`.

```bash
pnpm install
pnpm build
pnpm test
pnpm run lint
```

For faster CI-oriented test execution without coverage:

```bash
pnpm run test:ci
```

## Architecture

The capture pipeline is simple on purpose:

1. `inboxAppend()` or `inboxAppendRaw()` writes the Markdown note.
2. A post-write hook indexes that note into SQLite.
3. Retrieval commands read from SQLite, not from separate JSON metadata stores.

That keeps the core invariant intact: the note exists even if indexing fails.

## Scope Boundary

This branch is not trying to ship every idea ever written down for Blink.

It is focused on:

- fast local capture
- resilient local storage
- explicit recovery paths
- practical retrieval over captured notes

Anything outside that should justify itself against those goals before it lands.
