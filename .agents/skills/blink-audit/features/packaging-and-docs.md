# Packaging, npm `README.md` & Docs Hygiene

## Sub-features
- Self-contained npm `README.md` (zero broken `docs/*.md` or private repo URLs on npmjs.com)
- Native ESM package (`package.json`), typed Node/TS SDK (`sdk/index.js`, `sdk/index.d.ts`), and `MIT` `LICENSE`
- Platform binary launcher (`bin/blink.js`), release binary gate (`scripts/check-binaries.js`), and pack smoke gate (`scripts/smoke-pack.js`) with zero `postinstall` scripts
- Cryptographic `SHA256SUMS.txt` verification in standalone installers (`scripts/install.sh`, `scripts/install.ps1`) and reusable Homebrew formula generation (`scripts/render-homebrew-formula.js`)
- Version parity across `package.json`, `Cargo.toml`, and `blink/Cargo.toml`
- Architecture & toolchain hygiene (`rust-toolchain.toml`, `clippy.toml`, `deny.toml`, `scripts/check-architecture.js`)
- Up-to-date engineering docs (`docs/core-architecture.md`, `docs/install.md`)

## Owning files
- `README.md`
- `LICENSE`
- `package.json`
- `Cargo.toml`
- `blink/Cargo.toml`
- `bin/blink.js`
- `sdk/index.js`
- `sdk/index.d.ts`
- `scripts/check-binaries.js`
- `scripts/smoke-pack.js`
- `scripts/install.sh`
- `scripts/install.ps1`
- `scripts/render-homebrew-formula.js`
- `scripts/check-architecture.js`
- `scripts/check-bench.js`
- `scripts/audit-docs-and-pkg.js`
- `docs/core-architecture.md`
- `docs/install.md`

## How to reach it
Published to npm via `.github/workflows/release.yml` using `package.json` and `README.md`; executed locally via `npm run check` and `npm run audit:docs`.

## Driving it
```bash
node scripts/check-architecture.js
node scripts/audit-docs-and-pkg.js
npm run test:node
npm run check:pack
```

## Invariants
- `README.md` must never link to relative `docs/*.md` files or private `github.com/noodlemind/blink` URLs.
- `package.json` `repository.url` stays `git+https://github.com/noodlemind/blink.git` for npm OIDC trusted publishing.
- Every `SLASH_COMMANDS` command and every referenced repo file in `.agents/skills/blink-audit/features/*.md` must stay in sync with source code.
- `npm run check:bench` enforces release latency ceilings.

## Gotchas
- Keep `scripts/check-architecture.js` free of `cargo metadata` subprocess spawning inside constrained sandboxes; parse workspace `Cargo.toml` files directly.
