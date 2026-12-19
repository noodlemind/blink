# Packaging, npm `README.md` & Docs Hygiene

## Sub-features
- Self-contained npm `README.md` (zero broken `docs/*.md` or dead relative links on npmjs.com)
- Native ESM package (`package.json`), typed Node/TS SDK (`sdk/index.js`, `sdk/index.d.ts`), and `MIT` `LICENSE`
- Platform binary launcher (`bin/blink.js`, `bin/blink`), binary resolver (`scripts/resolve-binary.js`), native spawner (`scripts/launch-native.js`), release binary gate (`scripts/check-binaries.js`), Windows static-CRT check (`scripts/check-windows-runtime.js`), and pack smoke gate (`scripts/smoke-pack.js`) with zero `postinstall` scripts
- Cryptographic `SHA256SUMS.txt` verification in standalone installers (`scripts/install.sh`, `scripts/install.ps1`) and reusable Homebrew formula generation (`scripts/render-homebrew-formula.js`)
- Platform hotkey scripts (`platform/mac/blink.scpt`, `platform/win/blink-hotkey.ps1`)
- Version parity across `package.json`, `Cargo.toml`, `blink/Cargo.toml`, and `.release-please-manifest.json`
- Architecture & toolchain hygiene (`rust-toolchain.toml`, `clippy.toml`, `deny.toml`, `scripts/check-architecture.js`, `.github/workflows/rust-ci.yml`, `.github/workflows/release.yml`, `.github/workflows/audit.yml`)
- Up-to-date engineering docs (`docs/core-architecture.md`, `docs/install.md`)

## Owning files
- `README.md`
- `LICENSE`
- `package.json`
- `.release-please-manifest.json`
- `Cargo.toml`
- `blink/Cargo.toml`
- `bin/blink`
- `bin/blink.js`
- `sdk/index.js`
- `sdk/index.d.ts`
- `platform/mac/blink.scpt`
- `platform/win/blink-hotkey.ps1`
- `scripts/check-binaries.js`
- `scripts/check-windows-runtime.js`
- `scripts/launch-native.js`
- `scripts/resolve-binary.js`
- `scripts/smoke-pack.js`
- `scripts/smoke-native.js`
- `scripts/run-audit.js`
- `scripts/install.sh`
- `scripts/install.ps1`
- `scripts/render-homebrew-formula.js`
- `scripts/check-architecture.js`
- `scripts/check-bench.js`
- `scripts/audit-docs-and-pkg.js`
- `.github/workflows/release.yml`
- `.github/workflows/rust-ci.yml`
- `.github/workflows/audit.yml`
- `docs/core-architecture.md`
- `docs/install.md`

## How to reach it
Published to npm via `.github/workflows/release.yml` using `package.json` and `README.md`; executed locally via `npm run check`, `npm run audit`, and `npm run audit:docs`.

## Driving it
```bash
node scripts/check-architecture.js
node scripts/audit-docs-and-pkg.js
npm run test:node
npm run check:pack
```

## Invariants
- `README.md` must never link to relative `docs/*.md` files or broken relative paths on npmjs.com.
- `package.json` `repository.url` stays `git+https://github.com/noodlemind/blink.git` for npm OIDC trusted publishing.
- Every `SLASH_COMMANDS`, `MEET_SLASH_COMMANDS`, and `COMMANDS` entry and every referenced repo file in `.agents/skills/blink-audit/features/*.md` must stay in sync with source code.
- `npm run check:bench` enforces release latency and quality ceilings.

## Gotchas
- Keep `scripts/check-architecture.js` free of `cargo metadata` subprocess spawning inside constrained sandboxes; parse workspace `Cargo.toml` files directly (including `[dependencies.foo]`, `[target.*.dev-dependencies]`/`build-dependencies`, and dotted keys).
