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

## Releasing (maintainers)

`@noodlemind/blink` is **not on npmjs.org yet** (it only existed on GitHub Packages historically). npm requires the package to exist before you can configure [trusted publishing](https://docs.npmjs.com/trusted-publishers/) — OIDC cannot create a brand-new package name.

After the one-time bootstrap below, all future releases use OIDC from `release.yml` (no long-lived `NPM_TOKEN`).

### Bootstrap (one time only)

**Step 1 — GitHub Release with binaries**

```bash
git tag v0.3.0
git push origin v0.3.0
```

Wait for the **Release** workflow to finish. The `publish-npm` job will fail until step 3 — that is expected.

**Step 2 — Register the package on npm** (pick one)

*Option A — from your machine (recommended):*

```bash
npm login   # npm account with 2FA
npm publish --access public --registry https://registry.npmjs.org
```

*Option B — GitHub Actions (one-time token):*

1. Add a granular npm automation token as `NPM_TOKEN` repo secret.
2. Run **npm first publish (one-time)** from Actions → Run workflow.
3. Revoke the token when done.

**Step 3 — Enable trusted publishing**

CLI (after `npm login`):

```bash
npm trust github @noodlemind/blink \
  --file release.yml \
  --repo noodlemind/blink \
  --allow-publish
```

Or on npmjs.com: package **Settings → Trusted publishing → GitHub Actions**:

| Field | Value |
|-------|-------|
| Organization or user | `noodlemind` |
| Repository | `blink` |
| Workflow filename | `release.yml` |

**Step 4 — Lock down (recommended)**

On npm package settings → **Publishing access** → **Require 2FA and disallow tokens**.

`package.json` `repository.url` must stay `https://github.com/noodlemind/blink.git`.

### Ongoing releases

1. Bump `package.json` and `blink/Cargo.toml` / workspace version to match.
2. Merge to `main`.
3. Tag and push:

```bash
git tag v0.3.1
git push origin v0.3.1
```

The **Release** workflow builds binaries, creates a GitHub Release, and publishes to npm via OIDC.
