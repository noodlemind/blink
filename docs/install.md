# Installing Blink

Blink ships as a native Rust binary bundled per platform inside `@clype/blink`. Users do not need Rust or Cargo.

## npm (Recommended)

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

On Unix global installs, `scripts/link-native.js` (`postinstall`) replaces the npm shim with a direct symlink to `binaries/<platform>-<arch>/blink` when installed under `node_modules`. `bin/blink.js` remains intact so `npx` and `--ignore-scripts` always work.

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

1. `release-please` opens a release PR bumping `package.json`, `Cargo.toml`, and `blink/Cargo.toml` cleanly together.
2. Merging the release PR tags `vX.Y.Z`, triggering `.github/workflows/release.yml`, which builds all 4 platform binaries, verifies `scripts/check-binaries.js`, and publishes `@clype/blink` to npm via OIDC trusted publishing (`package.json` `repository.url` must stay bound to the repo).
