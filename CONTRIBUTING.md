# Contributing to Blink

Thanks for helping improve Blink!

## Prerequisites

- **Rust**: pinned toolchain in `rust-toolchain.toml` (`1.96.0`, with `rustfmt` and `clippy` components)
- **Node.js**: `18+` (for Node SDK tests, architecture boundary checks, and package smoke checks)
- **Python 3** *(optional)*: used by PTY TUI verification (`scripts/verify-pty.py`) and `bench/measure.py`

## Workspace Layout

```text
crates/blink-core/          # Thin Markdown kernel (capture, read, find, CAS mutate, paths, locking)
crates/blink-index-sqlite/  # Derived SQLite FTS5 + graph index (disposable)
crates/blink-mcp/           # Optional MCP stdio server (`blink ext mcp`)
blink/                      # Adapters, Blink engine facade, CLI, interactive TUI & REPL
sdk/                        # Zero-dependency native ESM + TypeScript SDK (`@clype/blink`)
```

Architecture invariants are documented in `docs/core-architecture.md` and enforced automatically by `scripts/check-architecture.js`:
- `blink-core` must remain storage/format agnostic (no SQLite, serde, or CLI concerns).
- `blink/src/cli/` calls `Blink` facade methods and never opens SQLite directly.
- Markdown files are always written before touching derived indexes.

## Local Development & Verification

Build and run locally:

```bash
cargo build --release --workspace
./target/release/blink --help
```

Before opening a pull request, run the factory verification suite:

```bash
npm run check         # fmt, clippy (all-features & --no-default-features), architecture boundaries, Node & Rust tests
npm run check:pack    # packs tarball and verifies clean CLI + ESM SDK install/import
npm run audit -- --quick   # docs/pkg parity, live store invariants, PTY TUI checks, benchmark gate
```

## Pull Request & Commit Conventions

PR titles are linted by `.github/workflows/pr-title-lint.yml` using **Conventional Commits** (`feat:`, `fix:`, `docs:`, `chore:`, `refactor:`, `test:`, `ci:`), because `release-please` uses them to determine version bumps and generate `CHANGELOG.md`.

- Keep changes focused and include tests for behavior or bug fixes.
- Update user-facing documentation (`README.md`, `docs/`) when CLI flags, commands, or SDK contracts change.
- Update golden snapshots intentionally only when contracts change (`UPDATE_SNAPSHOTS=1 cargo test ...`).
