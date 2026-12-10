# Markdown Kernel, Multi-Notebook & Sync Safety

## Sub-features
- Four kernel ports on `MarkdownSubstrate`: `CapturePort`, `ReadPort`, `FindPort`, `MutatePort`
- Domain refinement types (`ContentRev`, `NotebookName`, `NotebookRelPath`, `StableId`, `DocId`)
- Symlink-safe path containment, 16 MiB cap, atomic temp-file writes, and advisory locking
- Machine-local cache separation (`BLINK_CACHE_DIR` / `XDG_CACHE_HOME/blink` / OS cache) keeping `notebooks/` strictly `.md`-only
- Byte-preserving YAML 1.2 frontmatter parsing & patching (`PropOp`)
- Structured JSONL diagnostics (`BLINK_TRACE=1`)

## Owning files
- `crates/blink-core/src/domain.rs`
- `crates/blink-core/src/error.rs`
- `crates/blink-core/src/frontmatter.rs`
- `crates/blink-core/src/fs_safe.rs`
- `crates/blink-core/src/lib.rs`
- `crates/blink-core/src/lock.rs`
- `crates/blink-core/src/markdown.rs`
- `crates/blink-core/src/paths.rs`
- `crates/blink-core/src/ports.rs`
- `crates/blink-core/src/substrate.rs`
- `crates/blink-core/src/trace.rs`
- `crates/blink-core/src/types.rs`

## How to reach it
Any CLI/REPL write or `blink doc` command uses `MarkdownSubstrate` through `Blink`; cache path layout is controlled via `BLINK_HOME`, `BLINK_NOTEBOOK`, `BLINK_CACHE_DIR`, and `notebooks.json`.

## Driving it
```bash
cargo test -p blink-core --test contracts
cargo test -p blink-core --test substrate_v2
cargo test -p blink-core --test properties
```

## Invariants
- `blink-core` has zero SQLite, `serde_json`, or CLI dependencies.
- `<BLINK_HOME>/notebooks/<name>/` never receives `.sqlite`, `.lock`, `ops_wal.json`, `.offset`, or arbitrary non-`.md` / dotfile documents (`PutFile` requires `.md` without dotfile components).
- Symlink traversal and escaping relative paths (`../`, `~/...`, control chars, null bytes) are rejected fail-closed by `fs_safe`.
- `PutFile` / `AmendFile` enforce SHA-256 `expect_rev` CAS and notebook-wide unique `stable_id`s.
- Custom YAML frontmatter keys, quoted colons inside list items, and non-canonical scalars survive `PropOp` patches byte-for-byte.

## Gotchas
- All tests writing to disk MUST use temp directories (`BLINK_HOME` + `BLINK_CACHE_DIR`) — never touch `~/blink`.
- `clippy.toml` forbids `std::fs::write` everywhere and `unwrap_used` in production code.
