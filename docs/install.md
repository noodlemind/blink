# Installing Blink

Blink is a **native Rust binary**. The npm package **bundles a prebuilt binary for every supported platform**, so there's no separate binary download — `npm install` fetches only the package itself. Users do not need Cargo or Rust.

## Recommended: npm (global)

Requires [Node.js](https://nodejs.org/) 18+.

```bash
npm install -g @clype/blink
blink "hello world"
blink kubernetes
blink
```

What happens:

1. npm installs the package, which already contains the native binary for every supported platform
2. On Unix, a best-effort `postinstall` replaces npm's `blink` shim with a direct symlink to `binaries/<platform>-<arch>/blink` when the package sits under `node_modules`
3. `bin/blink.js` stays in the package and still launches that binary, so `npx` and `npm install --ignore-scripts` keep working
4. The postinstall script does not download anything, and a symlink failure does not fail the install

Supported platforms:

| OS | Architecture |
|----|--------------|
| Linux | x86_64 |
| macOS | Apple Silicon (arm64) |
| macOS | Intel (x86_64) |
| Windows | x86_64 |

Windows does not require a separate Visual C++ Redistributable: the bundled
executable statically links the runtime.

## One-off (no global install)

```bash
npx @clype/blink "quick note"
```

## Custom storage location (`blink home`)

If your environment restricts writing to `~/blink`, point Blink to any writable folder:

```bash
blink home ~/Documents/blink
# or via environment variable (supports ~ expansion):
export BLINK_HOME="~/Documents/blink"
```

## Migrating from `@noodlemind/blink`

The package moved to `@clype/blink`:

```bash
npm uninstall -g @noodlemind/blink
npm install -g @clype/blink
```

## Direct binary (no Node)

Release assets on [noodlemind/blink](https://github.com/noodlemind/blink/releases) are `blink-macos-arm64`, `blink-macos-x86_64`, `blink-linux-x86_64`, and `blink-windows-x86_64.exe`.

macOS and Linux, from a checkout:

```bash
sh scripts/install.sh
```

The script installs `blink` into `~/.local/bin`. Set `BLINK_INSTALL_DIR` to choose another directory, and `BLINK_VERSION` (for example `v0.9.0`) to pin a tag. The default is the latest release.

Windows (PowerShell):

```powershell
powershell -ExecutionPolicy Bypass -File scripts/install.ps1
```

That writes `blink.exe` under `%LOCALAPPDATA%\blink`.

## From source (developers)

Requires [Rust](https://rustup.rs):

```bash
git clone https://github.com/noodlemind/blink.git
cd blink
cargo build --release
./target/release/blink ++ "hello"
```

When developing inside the repo, `bin/blink` checks `binaries/<os>-<arch>/blink`, then `target/release/blink`, then `target/debug/blink`. `bin/blink.js` uses the same order.

## Hotkeys

After install, global hotkey scripts call `blink "text"` (or `blink ++ unquoted text`):

- macOS: `platform/mac/blink.scpt`
- Windows: `platform/win/blink-hotkey.ps1`

## Troubleshooting

**`blink: native binary missing for <platform>-<arch>`**

The package ships the binary for every supported platform, so a clean reinstall restores it:

```bash
npm install -g @clype/blink
```

Or build from source with `cargo build --release`.

**`blink: no prebuilt binary for <platform>-<arch>`**

Your OS/arch isn't in the supported set above. Build from source with Rust, or request a release target.

**A command exits without output on Windows**

Upgrade or reinstall Blink. Release builds are verified to be self-contained
and smoke-tested on Windows, macOS, and Linux:

```powershell
npm uninstall -g @clype/blink
npm install -g @clype/blink@latest
blink --version
blink --help
```

If the problem remains, invoke the packaged Node launcher directly to capture
its diagnostic:

```powershell
$npmRoot = npm root -g
node (Join-Path $npmRoot '@clype/blink/bin/blink.js') --help
```

## Releasing (maintainers)

`@clype/blink` is a **single package that bundles all four platform binaries** — no per-platform sub-packages, no runtime download. Releases publish via [trusted publishing](https://docs.npmjs.com/trusted-publishers/) (OIDC) from `release.yml`; no long-lived `NPM_TOKEN`.

### Bootstrap (one time only)

Trusted publishing can't be configured until the package exists, so the first publish uses a token.

**Step 1 — Register the package on npm**

1. Add a granular npm automation token (publish scope, `@clype`) as the `NPM_TOKEN` repo secret.
2. Run **npm first publish (one-time)** from Actions → Run workflow. It builds all four binaries, assembles `binaries/`, and publishes `@clype/blink`.

**Step 2 — Enable trusted publishing**

On npmjs.com: `@clype/blink` → **Settings → Trusted publishing → GitHub Actions**:

| Field | Value |
|-------|-------|
| Organization or user | `noodlemind` |
| Repository | `blink` |
| Workflow filename | `release.yml` |

> The npm **scope** is `@clype`, but OIDC binds to the **GitHub repo** `noodlemind/blink` — enter `noodlemind`/`blink` here, not `clype`.

**Step 3 — Revoke the token & lock down**

Revoke `NPM_TOKEN`, delete `npm-first-publish.yml`, and (optionally) set npm package **Settings → Publishing access → Require 2FA and disallow tokens**.

`package.json` `repository.url` must stay `git+https://github.com/noodlemind/blink.git` (OIDC binds to it).

### Ongoing releases

1. Bump `package.json`, `Cargo.toml` (`workspace.package.version`), and `blink/Cargo.toml` to the same version.
2. Merge to `main`.
3. Tag and push:

```bash
git tag v0.4.1
git push origin v0.4.1
```

`release.yml` builds the four binaries, assembles them into `binaries/`, verifies the tag matches `package.json` and `blink/Cargo.toml`, then publishes `@clype/blink` via OIDC. `prepublishOnly` refuses to publish if any binary is missing.
