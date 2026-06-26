# ADR 001: Rust Rewrite

## Status

Accepted

## Context

Node Blink (oclif + better-sqlite3 + classic-level) incurs ~200–500ms cold start per invocation. Capture path reads entire daily files and synchronously indexes into SQLite. This violates the ambient design goal: a hotkey-invoked CLI must feel instant.

## Decision

Rewrite Blink in Rust as a single static binary. Preserve markdown-on-disk as source of truth; SQLite FTS5 as derived index; async index queue on capture path.

## Consequences

- Node package deprecated; `blink/` Rust crate becomes primary
- Existing `~/blink/` data layout unchanged
- `index.sqlite` schema extended with `docid` column (v2)
- Hotkey scripts use `blink ++ <text>` for explicit capture; bare words default to recall

## Migration

1. Install Rust `blink` binary
2. Run `blink doctor` then `blink reindex` if index version < 2
3. Uninstall npm `@noodlemind/blink` when ready
