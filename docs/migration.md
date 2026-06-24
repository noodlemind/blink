# Migration: Node Blink → Rust Blink

## Overview

Rust Blink v0.3 preserves the `~/blink/` data layout. Existing daily markdown files and `index.sqlite` work unchanged.

## Steps

1. **Build or install** the Rust binary:
   ```bash
   cargo build --release
   # binary: target/release/blink
   ```

2. **Verify data**:
   ```bash
   blink doctor
   ```

3. **Upgrade index schema** (if migrating from v0.2):
   ```bash
   blink reindex
   ```

4. **Uninstall Node package** when ready:
   ```bash
   npm uninstall -g @noodlemind/blink
   ```

## Config (`~/blink/config.json`)

Optional. Defaults work without a config file.

```json
{
  "active_notebook": "active",
  "embed_provider": "none",
  "archive_after_days": 365
}
```

- `active_notebook` — notebook directory under `~/blink/notebooks/`
- `embed_provider` — `none` (default), `local`, or `cloud` for optional semantic tier
- `archive_after_days` — `blink doctor` moves older daily files to `archive/`

## Hotkey scripts

Use explicit capture:

```bash
blink ++ your note text
```

See `platform/mac/blink.scpt` and `platform/win/blink-hotkey.ps1`.

## What changed

| Node (v0.2) | Rust (v0.3) |
|-------------|-------------|
| `blink quick text` | `blink ++ text` or `blink text` (TTY) |
| `blink search q` | `blink q` (bare words) |
| Sync index on capture | Async index queue |
| oclif commands | Smart routing |

## Optional MCP

An MCP server is not bundled. Agent workflows can use `blink --json` for structured output. See plan Phase 4 for future MCP if demand is confirmed.
