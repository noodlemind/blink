# Local Web Companion (`blink web`)

## Sub-features
- Foreground loopback HTTP server (`blink web` / `blink serve`, introduced in `v0.13.0`) binding `127.0.0.1:4173` (or ephemeral fallback / `--port <N>` including `--port 0`) with `--no-open` and `--notebook <name|path>`
- One-time session token bootstrap (`/?token=<hex>`) exchanging into `HttpOnly; SameSite=Strict` `blink_session` cookie or `Authorization: Bearer <token>` API auth
- Defense-in-depth HTTP security (`Host` loopback check, `Sec-Fetch-Site` / `Origin` CSRF guards, per-request CSP nonce, `Cache-Control: no-store`, `X-Frame-Options: DENY`)
- Browser UI + REST API (`/api/meta`, `/api/notebook`, `/api/state`, `/api/day`, `/api/capture`, `/api/entry/edit`, `/api/parse-date`, `/api/date-preview`, `/api/tasks`, `/api/tasks/toggle`, `/api/tasks/priority`, `/api/search`, `/api/nodes`, `/api/node`, `/api/notes`, `/api/node/link-unlinked`, `/api/doc`) backed by `Blink` facade with CAS revisions and live notebook switching

## Owning files
- `blink/src/web/mod.rs`
- `blink/src/web/http.rs`
- `blink/src/web/api.rs`
- `blink/src/web/security.rs`
- `blink/src/web/assets/index.html`
- `blink/src/web/assets/app.css`
- `blink/src/web/assets/app.js`
- `blink/tests/web_model.rs`
- `blink/tests/web_server.rs`
- `scripts/run-audit.js`

## How to reach it
Run `blink web [--port N] [--no-open]` (or `blink serve`), or `blink --notebook <name> web`.

## Driving it
```bash
cargo test -p blink --test web_model
cargo test -p blink --test web_server
node scripts/run-audit.js --quick
```

## Invariants
- `blink/src/web/**` must talk only to `Blink` facade and `blink-core` types — never `blink_index_sqlite` or `rusqlite` (enforced by `scripts/check-architecture.js`).
- Binds strictly to `127.0.0.1` loopback; rejects non-loopback `Host` headers, cross-site `Sec-Fetch-Site` requests, disallowed `Origin` mutations, and unauthenticated `/api/*` calls with `401`/`403`.
- `blink/tests/web_model.rs` exhaustive BFS model check proves task `ref_hints` uniqueness, monotonic store `rev`, and fail-closed security rejection across all reachable states.
- Cleanly stops worker threads on `SIGINT`/`SIGTERM` (`blink/tests/web_server.rs` and `web-companion-smoke` in `scripts/run-audit.js`).

## Gotchas
- `blink --json web` is rejected as an interactive command; `blink web` prints its `url: http://127.0.0.1:<port>/?token=...` to stdout and stays in the foreground until `Ctrl+C`.
- Requires Cargo feature `web` (enabled by default in `blink/Cargo.toml`); `--no-default-features` returns `E_USAGE`.
