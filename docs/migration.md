# Migration: Blink v0.2 (Node) → v0.3 (Rust)

## Overview

Rust Blink v0.3 preserves the `~/blink/` data layout. Existing daily markdown files and `index.sqlite` work unchanged.

## Steps

1. **Install** the Rust Blink binary via npm (recommended):
   ```bash
   npm install -g @clype/blink
   ```
   This bundles the native binary for your platform — no Cargo required.

   Or build from source:
   ```bash
   cargo build --release
   # binary: target/release/blink
   ```
   Or download from [GitHub Releases](https://github.com/noodlemind/blink/releases).

2. **Verify data**:
   ```bash
   blink doctor
   ```

3. **Upgrade index schema** (if migrating from v0.2):
   ```bash
   blink reindex
   ```

4. **Remove the old Node v0.2 package** if still installed (oclif-based):
   ```bash
   npm uninstall -g @noodlemind/blink   # removes the old oclif package
   npm install -g @clype/blink          # native binary, bundled
   ```

## Config (`~/blink/config.json`)

Optional. Defaults work without a config file.

```json
{
  "active_notebook": "active",
  "archive_after_days": 365
}
```

- `active_notebook` — notebook directory under `~/blink/notebooks/`
- `archive_after_days` — `blink doctor` moves older daily files to `archive/`

## Hotkey scripts

Use explicit capture:

```bash
blink ++ your note text
```

See `platform/mac/blink.scpt` and `platform/win/blink-hotkey.ps1`.

## What changed

| v0.2 (Node) | v0.3 (Rust) |
|-------------|-------------|
| `blink quick text` | `blink ++ text` or `blink text` (TTY) |
| `blink search q` | `blink q` (bare words) |
| Sync index on capture | Async index queue |
| oclif commands | Smart routing |
| npm install | `cargo build` or release binary |

## Agent output

Pass `--json` on any command for structured output:

```bash
blink kubernetes --json
blink doctor --json
blink ++ "note" --json
```
