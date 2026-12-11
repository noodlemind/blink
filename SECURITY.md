# Security Policy

## Reporting a Vulnerability

Please do **not** open a public GitHub issue for security vulnerabilities.

Instead, report vulnerabilities privately through **GitHub Security Advisories** (`Security` tab -> `Report a vulnerability`) or by emailing `bvkcp1989@gmail.com`. Please include:
- Blink version (`blink --version`) and OS/architecture
- Steps to reproduce or proof of concept
- Affected crate, CLI subcommand, MCP tool, or SDK method

We aim to acknowledge reports within 48 hours and coordinate a fix before public disclosure.

## Supported Versions

Security fixes apply to the latest released minor version on `main`.

## Security Model & Guarantees

- **Local-first Markdown storage**: Plain `.md` files remain the source of truth; derived indexes and locks stay outside synced notebook folders.
- **Path & symlink containment**: Document reads/writes validate containment within the active notebook, rejecting path traversal, colon/drive prefixes, NUL/control bytes, and symlink escapes.
- **Zero npm install scripts**: `@clype/blink` runs no `postinstall` or lifecycle scripts during installation.
- **Checksum-verified standalone binaries**: Direct GitHub Release installers (`scripts/install.sh` and `scripts/install.ps1`) fail closed against `SHA256SUMS.txt`.
- **Untrusted content envelopes**: Structured `--json` responses tag user-authored note content with `content_trust: "untrusted"`.
