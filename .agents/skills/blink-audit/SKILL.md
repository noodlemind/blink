---
name: blink-audit
description: >-
  PStack / Lauren Tan style audit and verification routine for Blink.
  Use when auditing the codebase for bugs, checking TUI/CLI/feature-map drift,
  running pre-release verification, or hunting edge-case failures with reproducible proof.
---

# Blink Audit & Verification Routine

Built around Lauren Tan's (`@poteto`) **pstack** workflow (*"Verification Is All You Need"*, Inverse Trust Pyramid, Living Feature Map, Proof-Only `interrogate`, `maintain-verification-skill`, and `correct` / `no-prose`):

> **"It compiles" is never proof.** Every bug finding must carry a failing reproducer (test, CLI command, or PTY transcript), and every confirmed fix must leave an automated guard in the factory rather than extra prose in `AGENTS.md`.

---

## Loop 1: Verify (`npm run audit`)

Run the deterministic verification & live harness suite first:

```bash
npm run audit
```

(Use `node scripts/run-audit.js --quick` when iterating after local edits, then finish with full `npm run audit`.)

Stages executed:
1. **`factory-check`** (`npm run check`): `cargo fmt --all -- --check`, `clippy -D warnings` (workspace all-features + `--no-default-features`), `scripts/check-architecture.js`, Node unit tests (`resolve-binary`, `check-binaries`, `check-architecture`, `audit-docs-and-pkg`), Rust workspace tests (property fuzzers, TUI `composer_state_model`, differential, golden contracts, `wal_model` BFS, fault injection), and `--no-default-features` tests.
2. **`docs-and-pkg`** (`node scripts/audit-docs-and-pkg.js`): audits `README.md` npm link safety, `docs/*.md` accuracy vs live `SCHEMA_VERSION` and disk paths, manifest version parity (including `.release-please-manifest.json`), and `SLASH_COMMANDS`, `MEET_SLASH_COMMANDS`, `COMMANDS`, plus file/section coverage across `.agents/skills/blink-audit/features/*.md`.
3. **`release-build`**: builds `target/release/blink`.
4. **`live-store-invariants`**: runs real multi-notebook `blink ++`, `doc put`/`amend`/`trail append`/`supersede`/`graph`, and `BLINK_TRACE=1 blink doctor --verify` in an isolated temp home, asserting JSON envelopes, JSONL trace output, and strictly `.md`-only notebook trees.
5. **`web-companion-smoke`**: starts `blink web --port 0 --no-open`, verifies loopback binding, auth enforcement (`401` unauthenticated vs `Bearer` token), `POST /api/capture` + `GET /api/day`, and clean `SIGINT` shutdown.
6. **`pty-tui-journeys`** (`python3 scripts/verify-pty.py`): drives a real interactive PTY across `/today` vs `/today all`, page jump -> `/today` -> natural-language dates + `Esc` literal, `/page` live auto-suggest, `/nb` settings dashboard + live notebook switch, and disk isolation.
7. **`bench-gate`** (`npm run check:bench`): enforces capture/recall/startup latency and quality budgets.

---

## Loop 2: Maintain (`maintain-verification-skill` pattern)

A feature map rots the moment code changes. Periodically run parallel read-only `research` subagents — one per feature spec under `.agents/skills/blink-audit/features/` (`cli-routing.md`, `tui-repl.md`, `web-companion.md`, `kernel-and-sync.md`, `index-and-doc-api.md`, `packaging-and-docs.md`) — comparing:
- Every file, command, flag, and keybinding listed in the spec against current source code.
- Whether recent changes introduced new features, modes, or gotchas not yet covered by `scripts/verify-pty.py`, `blink/tests/composer_state_model.rs`, or `scripts/audit-docs-and-pkg.js`.
- Update the affected `features/*.md` spec and harness whenever drift is found.

---

## Loop 3: Adversarial Interrogate (`interrogate` + `blast-radius` pattern)

When hunting for latent bugs or reviewing a non-trivial diff:
1. Spawn parallel adversarial `research` subagents targeting high-risk slices:
   - TUI state transitions (`composer*.rs`, `repl*.rs`, `dates.rs`)
   - Kernel / lock / path safety / YAML frontmatter (`crates/blink-core/src/`)
   - Index parity / WAL / MCP security / CLI `--json` (`blink-index-sqlite`, `doc.rs`, `wal.rs`, `blink-mcp`)
2. **Proof-Only Rule (Mandatory)**: Never promote a theoretical suspicion to a bug report. Every candidate defect must either:
   - Be backed by a minimal failing reproducer (failing Rust/Node test, failing CLI invocation + output, or failing PTY transcript), OR
   - Be explicitly separated under **Hypotheses Not Reproduced / Areas Verified Clean**.
3. Report confirmed findings sorted by severity with owning `file://` path, reproducer, observed output, and expected behavior.

---

## Loop 4: Correct & No-Prose (`correct` + `no-prose` pattern)

1. Fix confirmed root causes — never patch around symptoms.
2. Promote the bug class down the Inverse Trust Pyramid into a deterministic check (`clippy.toml`, `scripts/check-architecture.js`, `blink/tests/composer_state_model.rs`, `scripts/verify-pty.py`, `scripts/audit-docs-and-pkg.js`, or crate integration tests).
3. Audit `.agents/` and `docs/` with a `no-prose` mindset: delete stale docs/instructions instead of piling on markdown rules, keep every bullet tied to an executable check, and re-run `npm run audit` until exit code `0`.
