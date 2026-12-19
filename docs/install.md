# Installing Blink

Blink ships as a native Rust binary bundled per platform inside `@clype/blink`. Users do not need Rust or Cargo.

## Homebrew (macOS & Linux)

Installs the native `blink` binary directly with no Node.js or Rust toolchain required:

```bash
brew install noodlemind/tap/blink
blink
```

## npm (Recommended for Node/TS Environments)

Requires Node.js 18+:

```bash
npm install -g @clype/blink
blink
```

One-off usage without a global install:

```bash
npx @clype/blink "quick note"
```

Supported targets:
- macOS Apple Silicon (`darwin-arm64`)
- macOS Intel (`darwin-x64`)
- Linux (`linux-x64`)
- Windows (`win32-x64`, statically linked CRT)

Blink ships zero npm install scripts (`postinstall` is omitted) and launches cleanly across `npm install -g`, `npx`, and `--ignore-scripts` via `bin/blink.js`. Standalone direct binaries with SHA-256 verification are also available via `scripts/install.sh` and `scripts/install.ps1`.

## Build from Source

Requires Rust (`rust-toolchain.toml` pins the workspace toolchain):

```bash
cargo build --release --workspace
./target/release/blink ++ "hello"
```

Optional MCP server binary (`blink ext mcp`):

```bash
cargo build --release -p blink-mcp
```

Inside a checkout, `bin/blink` and `bin/blink.js` resolve `binaries/<os>-<arch>/blink`, then `target/release/blink`, then `target/debug/blink`.

## Releasing (Maintainers)

1. `release-please` opens a release PR bumping `package.json`, `Cargo.toml`, `blink/Cargo.toml`, and `.release-please-manifest.json` together.
2. Merging the release PR tags `vX.Y.Z`, triggering `.github/workflows/release.yml`, which builds all 4 platform binaries, generates `SHA256SUMS.txt`, verifies `scripts/check-binaries.js` and `scripts/smoke-pack.js`, publishes `@clype/blink` to npm via OIDC trusted publishing (`package.json` `repository.url` must stay bound to the repo), and updates the Homebrew formula via `scripts/render-homebrew-formula.js`.
