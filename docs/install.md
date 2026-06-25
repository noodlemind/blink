# Installing Blink

Blink is a **native Rust binary**. The npm package is a thin installer — it downloads the right binary for your OS during `npm install`. Users do not need Cargo or Rust.

## Recommended: npm (global)

Requires [Node.js](https://nodejs.org/) 18+.

```bash
npm install -g @noodlemind/blink
blink ++ "hello world"
blink kubernetes
```

What happens:

1. npm installs a small wrapper (`bin/blink.js`)
2. `postinstall` downloads the matching binary from [GitHub Releases](https://github.com/noodlemind/blink/releases)
3. `blink` on your PATH runs the native binary — no Node on the hot path

Supported platforms:

| OS | Architecture |
|----|--------------|
| Linux | x86_64 |
| macOS | Apple Silicon (arm64) |
| macOS | Intel (x86_64) |
| Windows | x86_64 |

## One-off (no global install)

```bash
npx @noodlemind/blink ++ "quick note"
```

## From source (developers)

Requires [Rust](https://rustup.rs):

```bash
git clone https://github.com/noodlemind/blink.git
cd blink
cargo build --release
./target/release/blink ++ "hello"
```

When developing inside the repo, `bin/blink.js` automatically uses `target/release/blink` if present.

## Manual binary (no npm)

Download the artifact for your platform from [GitHub Releases](https://github.com/noodlemind/blink/releases) and put it on your `PATH` as `blink`.

## Hotkeys

After install, global hotkey scripts call `blink ++ <text>`:

- macOS: `platform/mac/blink.scpt`
- Windows: `platform/win/blink-hotkey.ps1`

## Troubleshooting

**`blink: native binary not found`**

- Ensure a GitHub release exists for your package version (`v0.3.0` etc.)
- Re-run: `npm install -g @noodlemind/blink`
- Or build from source with `cargo build --release`

**Skip download (git checkout / CI)**

```bash
BLINK_SKIP_NATIVE_DOWNLOAD=1 npm install
```

**Unsupported platform**

Build from source with Rust, or request a release target.
