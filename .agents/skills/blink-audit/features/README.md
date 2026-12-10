# Blink Feature Map

Per-feature verification specifications for `blink-audit` (modeled on `pstack` `create-verification-skill` / `maintain-verification-skill`).

| Area | Spec | Primary Harnesses |
|------|------|-------------------|
| CLI Routing, Capture & Editor Open | [cli-routing.md](cli-routing.md) | `blink/tests/route_properties.rs`, `blink/tests/golden_contracts.rs`, `blink/tests/integration.rs` |
| Interactive TUI Composer & REPL | [tui-repl.md](tui-repl.md) | `scripts/verify-pty.py`, `blink/tests/composer_state_model.rs`, `blink/tests/repl.rs` |
| Markdown Kernel, Multi-Notebook & Sync | [kernel-and-sync.md](kernel-and-sync.md) | `crates/blink-core/tests/contracts.rs`, `crates/blink-core/tests/properties.rs`, `crates/blink-core/tests/substrate_v2.rs` |
| Derived Index, `blink doc` API, WAL & MCP | [index-and-doc-api.md](index-and-doc-api.md) | `blink/tests/differential.rs`, `blink/tests/wal_model.rs`, `blink/tests/doc_cli.rs`, `crates/blink-mcp/tests/mcp_golden.rs` |
| Packaging, npm `README.md` & Docs Hygiene | [packaging-and-docs.md](packaging-and-docs.md) | `scripts/audit-docs-and-pkg.js`, `scripts/check-architecture.js`, `scripts/smoke-native.js` |

## Interactive `SLASH_COMMANDS` Registry Coverage

Every top-level slash command in `blink/src/cli/composer.rs` (`SLASH_COMMANDS`) maps to [tui-repl.md](tui-repl.md):
`/today`, `/day`, `/page`, `/search`, `/tasks`, `/links`, `/notes`, `/notebooks`, `/done`, `/meet`, `/edit`, `/undo`, `/back`, `/forward`, `/clear`, `/help`, `/quit`.
