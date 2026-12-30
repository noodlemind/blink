# CLI Routing, Capture & Editor Open

## Sub-features
- Bare-word recall vs quoted/`+`/`++` capture (`resolve_route`)
- `--` end-of-options guard and global `--home` / `--notebook` / `--json` / `--batch` / `--port` / `--no-open` flags
- Registered `COMMANDS` in `blink/src/cli/route.rs`: `block`, `meet`, `recent`, `todo`, `todos`, `task`, `tasks`, `search`, `find`, `version`, `get`, `open`, `note`, `nodes`, `backlinks`, `promote`, `flush`, `doctor`, `reindex`, `bench`, `home`, `doc`, `ext`, `web`, `serve`, `help`
- `blink open <query>` blocking GUI editor launch (`$VISUAL` / `$EDITOR`) & conflict recovery
- `blink block` stdin/editor capture & `blink doctor [--verify] [--json]`
- External extensions (`blink ext <name>`) forwarding `--home` & `--notebook`

## Owning files
- `blink/src/cli/route.rs`
- `blink/src/cli/app.rs`
- `blink/src/cli/open.rs`
- `blink/src/cli/block.rs`
- `blink/src/cli/output.rs`
- `blink/src/cli/todo.rs`
- `blink/src/cli/doctor.rs`
- `blink/src/cli/ext.rs`

## How to reach it
Invoke `blink` with arguments from a shell (`blink "note"`, `blink ++ words`, `blink search query`, `blink open topic`, `blink doctor --verify --json`, `blink web`, `blink ext <name>`).

## Driving it
```bash
cargo test -p blink --test route_properties
cargo test -p blink --test golden_contracts
cargo test -p blink --test integration
node scripts/smoke-native.js && node scripts/smoke-native.js --launcher
```

## Invariants
- Searching notes (`blink search`, bare words, live `?`) matches every word in any order; a query wrapped in double quotes matches the phrase. `blink doc search` keeps matching several words as one phrase.
- When a search finds nothing, spelling suggestions and the `blink ++` hint go to `stderr`; `stdout` stays `no matches`.
- `+idea` as a single non-spaced token recalls `+idea`, never captures.
- `--` preserves every trailing token verbatim for routing.
- Capture writes the Markdown file before any derived SQLite work.
- `blink open` rejects unknown non-blocking editors unless `BLINK_EDITOR_BLOCKS=1` or a blocking flag is present, and saves CAS conflict backups to `state/recovery/`.
- `blink doctor --verify` exits `1` on duplicate IDs, unreadable UTF-8, pending/corrupt WAL entries, read-only SQLite drift, or unsafe cache permissions.

## Gotchas
- `blink open` tests override `VISUAL`/`EDITOR` with a fake script — never spawn real GUI editors in CI.
- Keep JSON output schema identical to `blink/tests/snapshots/*.json` unless updating contracts intentionally.
