# Blink – Ambient CLI Note‑Taking Tool (v0.10)

## 1 · Product Overview

Blink is a keyboard‑first, text‑only CLI that lets you capture ideas in a blink, organise them with backlinks & tags, and keep everything in plain‑text Markdown files on your local drive. It is deliberately offline‑first and minimal, yet extensible through a plugin system (voice, AI, sync, visual‑graph). fileciteturn0file0

---

## 2 · Design Principles

|  #  |  Principle                                                                               |  Practical Test                          |
| --- | ---------------------------------------------------------------------------------------- | ---------------------------------------- |
|  1  | **Instant Utility** – one command, idea captured.                                        | `blink ++ "idea"` completes < 50 ms.     |
|  2  | **Invisible Complexity** – sane defaults; power behind simple flags _or_ optional shell. | `blink --help` fits one screen.          |
|  3  | **Quiet Aesthetics** _(Ive)_ – terse output, soft colours, no banners.                   | Success = `✔`, error = single red line. |
|  4  | **Less, but Better** _(Rams)_ – each feature eliminates friction, never piles options.   | New sub‑command must shorten a workflow. |
|  5  | **Future‑Proof Plain Text** – Markdown + ISO filenames survive decades.                  | Open a note with `cat`; still readable.  |

---

## 3 · Core Functionality (v1)

| Area                    | Behaviour                                          | Commands                       |
| ----------------------- | -------------------------------------------------- | ------------------------------ |
| **Quick Capture**       | Single‑line append to today’s note.                | `blink <text…>` / `blink ++`   |
| **Interactive Shell**   | Optional REPL with `/commands` and `++` shorthand. | `blink shell` or plain `blink` |
| **Block Capture**       | Multiline via `$EDITOR` or piped stdin.            | `blink block`                  |
| **Session Capture**     | Buffered meeting notes (`start /end`).             | `blink meet start`, `/end`     |
| **Templates**           | Handlebars Markdown templates.                     | `blink template …`             |
| **Backlinks & Tags**    | Auto‑extract, update JSON index.                   | _internal_                     |
| **Search**              | Regex / fuzzy search within active notebook.       | `blink search <q>`             |
| **Plot / Graph Export** | Stats to plot‑cli → ASCII/SVG/live graphs.         | `blink plot <type>`            |
| **Archive / Notebook**  | Rotate or switch notebooks.                        | `blink archive`, `blink use`   |
| **Recovery**            | Resume unfinished buffers on launch.               | _startup_                      |
| **Concurrency Lock**    | Atomic append across windows.                      | _internal_                     |
| **Help & Docs**         | Narrative help, `/help` in shell.                  | `blink --help`                 |

---

## 4 · File Layout

```text
~/blink/
├── notebooks/
│   ├── active/            # default context
│   │   ├── 2025-06-11.md
│   │   ├── backlinks.json
│   │   └── tags.json
│   └── 2024/              # archived notebook
├── templates/
│   ├── meeting.md
│   ├── quicknote.md
│   └── tasklist.md
├── recovery/              # unfinished buffers
└── config.json            # user prefs
```

---

## 5 · Capture Modes

### 5.1 Universal Quick Capture ("++")

- **Entry points** – CLI arg (`blink ++ <text>`), shell shorthand (`++`), global hotkey shims.
- **Write path** – Append to `inbox.log` → enqueue event → flush to daily note asynchronously.
- **Latency budget** – < 50 ms (one‑shot), < 70 ms (inside shell).
- **Optional hotkeys** – macOS users can import `platform/mac/blink.scpt` as a
  Quick Action and assign a shortcut. Windows users can run
  `platform/win/blink-hotkey.ps1` and map it to a global key.

### 5.2 Block Capture

- Launches `$EDITOR` when stdin is TTY; otherwise reads piped stdin.
- Upon save, content is parsed for links & tags, then appended atomically.

### 5.3 Session / Meeting

- `blink meet start <title>` opens raw‑mode buffer; slash helpers `/todo`, `/tag`, `/link`, `/end`, `/cancel`.
- Header `### 📝 <title> (start–end)` inserted on `/end`.

---

## 6 · Interactive Shell

| Aspect             | Detail                                                                                   |
| ------------------ | ---------------------------------------------------------------------------------------- |
| **Invocation**     | `blink shell` or bare `blink` (no args).                                                 |
| **Prompt**         | `blink ▸ `                                                                               |
| **Shorthands**     | `++` quick‑capture; `/search`, `/plan`, `/meet`, `/quit`.                                |
| **History**        | Readline history saved to `~/.blink/history`.                                            |
| **Tab‑completion** | Disabled until first `<TAB>` to keep first keystroke immediate; then cycles `/commands`. |
| **Performance**    | Startup < 300 ms; in‑shell `++` < 70 ms.                                                 |
| **Exit**           | `/quit`, `Ctrl‑D`.                                                                       |

---

## 7 · Plot Integration

| Graph Type                                                                                | Purpose                            | Command                         |
| ----------------------------------------------------------------------------------------- | ---------------------------------- | ------------------------------- |
| `activity‑timeline`                                                                       | Sparkline of daily note counts.    | `blink plot activity-timeline`  |
| `tag‑constellations`                                                                      | Tag co‑occurrence network.         | `blink plot tag-constellations` |
| `project‑radar`                                                                           | Open tasks per project vs time.    | `blink plot project-radar`      |
| `knowledge‑diff`                                                                          | Histogram of added/modified notes. | `blink plot knowledge-diff`     |
| *Default renderer* = inline ASCII; `--svg` writes SVG; `--live` streams via plot‑cli TUI. |                                    |                                 |

---

## 8 · Index Strategy & Data Pipeline

- **Schema v1**

```ts
interface QuickCapture {
  id: ULID;
  ts: ISODateString;
  text: string;
  context?: {
    cwd?: string;
    git?: string;
    window?: string;
  };
  layer: 'session' | 'project' | 'user';
}
```

- **Fallback queue** – RocksDB ring buffer beside `inbox.log`; drained via `blink --flush`.
- **JSON indices** – `backlinks.json`, `tags.json` updated on every write; atomic temp+rename.

---

## 9 · Archive Rotation

- `blink archive --before <YYYY‑MM‑DD>` moves matching notes & indices to `notebooks/<slug>/`.
- `blink use <slug>` switches active notebook via `config.json`.

---

## 10 · CLI Aesthetics

- 80‑column layout; headings in soft grey; unicode bullets.
- Success = solitary `✔`; errors = single red line; stack traces only behind `-v`.
- SVG graphs follow 4‑pt baseline grid; ASCII graphs respect terminal theme.

---

## 11 · Future Extensions (v2+)

- Voice capture pipe: `blink voice | blink`.
- AI summariser: `blink summary <note>`.
- Real‑time collaborative notebook sync.

---

## 12 · Task Breakdown – Implementation‑Ready

> _All tasks include explicit file paths, function signatures, and test expectations so an autonomous agent (e.g., OpenAI Codex) can implement and verify without extra guidance._
>
> **Folder convention**: `src/` runtime · `test/` Jest specs · `bin/run` oclif bootstrap · TypeScript ESM.

### 12.1 Bootstrap & Tooling – **Feature F‑0 (✔)**

| Task‑ID   | Description                                                         | Deliverables                                               | Status |
| --------- | ------------------------------------------------------------------- | ---------------------------------------------------------- | ------ |
| **T‑0.1** | Initialise oclif TS project `@clype/blink`.                         | `package.json`, `tsconfig.json`, `bin/run`, `src/index.ts` | ✔     |
| **T‑0.2** | Configure ESLint + Prettier (Airbnb).                               | `eslint.config.js`, `.prettierrc`                          | ✔     |
| **T‑0.3** | Add Jest w/ ts‑jest; CI fails < 90 % coverage.                      | `jest.config.ts`, GitHub Action                            | ✔     |
| **T‑0.4** | GitHub Actions matrix: ubuntu‑latest, macos‑latest, windows‑latest. | `.github/workflows/ci.yml`                                 | ✔     |

### 12.2 Runtime Foundation – **Feature F‑1 (✔)**

| Task‑ID   | Description                                                      | Tests                   | Status |
| --------- | ---------------------------------------------------------------- | ----------------------- | ------ |
| **T‑1.1** | `ConfigService` loads `~/blink/config.json` or returns defaults. | Mock FS → defaults path | ✔     |
| **T‑1.2** | `PathService` resolves notebook dirs (`active/`, `archive/…`).   | Cross‑OS unit           | ✔     |
| **T‑1.3** | `init()` bootstrap creates folder tree on first run.             | tmp‑dir integration     | ✔     |

### 12.3 Quick Capture – **Feature F‑2**

| Task‑ID           | Steps                                                                                                               | Notes                   | Status |
| ----------------- | ------------------------------------------------------------------------------------------------------------------- | ----------------------- | ------ |
| **T‑2.1** ‑ T‑2.8 | Original flow: arg parse → daily file → lock → append → extract links/tags → update indices → success tick → tests. | Completed ✔            | ✔     |
| **T‑2.9**         | Extract `inboxAppend(text, ctx)` util returning `Promise<NoteRef>`.                                                 | new `src/core/inbox.ts` | ✔     |
| **T‑2.10**        | RocksDB fallback queue on outbox failure.                                                                           | `src/core/fallback.ts`  | ✔     |
| **T‑2.11**        | Platform hotkey shims (mac Service, Win launcher).                                                                  | `platform/*`            | ✔     |
| **T‑2.12**        | CI latency guard < 50 ms (`blink ++`).                                                                              | `test/perf.spec.ts`     | ✔ |

### 12.4 Block Capture – **Feature F‑3**

| Task‑ID   | Description                                               | Status |
| --------- | --------------------------------------------------------- | ------ |
| **T‑3.1** | If stdin TTY → open `$EDITOR`; else read piped stdin.     | ✔     |
| **T‑3.2** | On save, reuse F‑2 pipeline for multiline body.           | ✔     |
| **T‑3.3** | Tests: editor mocked, heredoc pipe, newline preservation. | -      |

### 12.5 Session / Meeting – **Feature F‑4**

| Task‑ID   | Description                                                               | Status |
| --------- | ------------------------------------------------------------------------- | ------ |
| **T‑4.1** | `blink meet start <title>` creates in‑mem `SessionContext`.               | ✔     |
| **T‑4.2** | Raw‑mode readline; recognise `/end`, `/cancel`, `/todo`, `/tag`, `/link`. | -      |
| **T‑4.3** | On `/end`, compute header and write via F‑2 flow.                         | ✔     |
| **T‑4.4** | Crash recovery → `.buf` file; prompt on next launch.                      | ✔     |
| **T‑4.5** | Tests: happy path, cancel, crash recovery.                                | ✔     |

### 12.6 Templates – **Feature F‑5**

| Task‑ID   | Detail                                                                               | Status |
| --------- | ------------------------------------------------------------------------------------ | ------ |
| **T‑5.1** | `TemplateService.loadAll()` reads `.md` templates.                                   | ✔     |
| **T‑5.2** | `blink template list` shows names & description.                                     | ✔     |
| **T‑5.3** | `blink template use <name> [args]` prompts via **inquirer**, renders via Handlebars. | -      |
| **T‑5.4** | `blink template new <name>` copies stub and opens editor.                            | ✔     |
| **T‑5.5** | Tests: placeholder injection, interactive mock, error cases.                         | ✔     |

### 12.7 Indexing – **Feature F‑6**

| Task‑ID   | Detail                                                    | Status |
| --------- | --------------------------------------------------------- | ------ |
| **T‑6.1** | Implement `JsonIndex` with `addLink`, `addTag`, `query*`. | -      |
| **T‑6.2** | Writes atomic (temp + rename).                            | ✔     |
| **T‑6.3** | Tests: backlink round‑trip, tag queries, auto‑repair.     | ✔     |

### 12.8 Search – **Feature F‑7**

| Task‑ID   | Detail                                                             | Status |
| --------- | ------------------------------------------------------------------ | ------ |
| **T‑7.1** | `blink search <query>` uses `ripgrep` if available else JS stream. | -      |
| **T‑7.2** | Flags: `--date`, `--tag`, `--regex`, `--json`.                     | ✔     |
| **T‑7.3** | Tests: date filter, tag filter, fallback path.                     | ✔     |

### 12.9 Archive / Notebook Rotation – **Feature F‑8**

| Task‑ID   | Detail                                                               | Status |
| --------- | -------------------------------------------------------------------- | ------ |
| **T‑8.1** | `blink archive --before <date> --name <slug>` moves files & indices. | -      |
| **T‑8.2** | `blink notebooks` lists notebooks with counts, last modified.        | ✔     |
| **T‑8.3** | `blink use <slug>` updates config & env var.                         | ✔     |
| **T‑8.4** | Tests: dry‑run, force overwrite, config persistence.                 | ✔     |

### 12.10 Concurrency & Recovery – **Feature F‑9**

| Task‑ID   | Detail                                                     | Status |
| --------- | ---------------------------------------------------------- | ------ |
| **T‑9.1** | `withFileLock` wrapper (UNIX flock + Win32 mutex).         | ✔     |
| **T‑9.2** | Integration: two procs writing concurrently; assert order. | -      |
| **T‑9.3** | Startup recovery scanner for stale `.buf` files.           | ✔     |

### 12.11 Help, UX, Aesthetics – **Feature F‑10**

| Task‑ID    | Detail                                             | Status |
| ---------- | -------------------------------------------------- | ------ |
| **T‑10.1** | Narrative‑first `--help` rewrite.                  | ✔     |
| **T‑10.2** | `ErrorHandler`: single‑line errors, stack on `-v`. | -      |
| **T‑10.3** | Success tick & colour utilities in `src/ui/`.      | ✔     |
| **T‑10.4** | Snapshot tests for help output.                    | ✔     |

### 12.12 Distribution – **Feature F‑11**

| Task‑ID    | Detail                                                   | Status |
| ---------- | -------------------------------------------------------- | ------ |
| **T‑11.1** | GitHub Action: `npm version` + `npm publish` on tag.     | ✔     |
| **T‑11.2** | `goreleaser.yaml` produces single‑binary + Homebrew tap. | -      |

### 12.13 Interactive Shell – **Feature F‑12**

| Task‑ID    | Description                                        | Status |
| ---------- | -------------------------------------------------- | ------ |
| **T‑12.1** | `shell` entry in `bin/run`; fallback when no args. | -      |
| **T‑12.2** | Command router for `/search`, `/help`, `/quit`.    | -      |
| **T‑12.3** | Persist readline history (`~/.blink/history`).     | ✔     |
| **T‑12.4** | Tab‑completion for `/commands`.                    | ✔     |
| **T‑12.5** | CI perf: shell startup < 300 ms.                   | ✔     |

### 12.14 Plot‑CLI Integration – **Feature F‑13**

| Task‑ID    | Description                                     | Status |
| ---------- | ----------------------------------------------- | ------ |
| **T‑13.1** | `PlotService` converts stats → plot‑cli JSON.   | -      |
| **T‑13.2** | `blink plot <type>` command with ASCII default. | -      |
| **T‑13.3** | Flags `--svg`, `--live` proxy to plot‑cli.      | ✔     |
| **T‑13.4** | Docs with sample graphs & asciicast.            | ✔     |

### 12.15 Latency Benchmark – **Feature F‑14**

| Task‑ID    | Description                                                                | Status |
| ---------- | -------------------------------------------------------------------------- | ------ |
| **T‑14.1** | `benchmark.ts` runs 100× capture, asserts P95 < 50 ms (CI fail otherwise). | -      |

---

## 13 · Acceptance Criteria · Acceptance Criteria

1. **Cross‑platform parity** – All commands function on macOS (Intel+Apple Silicon), Ubuntu LTS, Windows 10/11.
2. **Performance** – Quick‑capture < 50 ms; shell startup < 300 ms; in‑shell capture < 70 ms.
3. **Reliability** – No unhandled rejections; non‑zero exit on failure with friendly message.
4. **Data integrity** – Concurrent writes never corrupt notes or indices (tested in **T‑9.2**).
5. **Coverage** – Jest ≥ 90 % lines / 85 % branches.
6. **Idempotent bootstrap** – Running Blink twice in a clean dir yields identical state.
7. **Archival rotation** – `blink archive --before` moves 5 k+ files in < 30 s without regression.
8. **Help UX** – `blink --help` and every sub‑command `--help` include concrete examples.
9. **No global pollution** – Blink writes solely inside `~/blink` (or `BLINK_HOME`).
10. **Clean uninstall** – Removing `~/blink` and npm package leaves zero residue.

---

## 14 · Glossary

| Term               | Meaning                                                      |
| ------------------ | ------------------------------------------------------------ |
| **Note**           | Markdown block inside a daily file.                          |
| **Quick Capture**  | Instant note entry via `blink ++` or shell `++`.             |
| **Session**        | Buffered capture mode tied to one terminal instance.         |
| **Shell**          | Optional REPL invoked with `blink shell` or bare `blink`.    |
| **Plot**           | Visual graph export powered by plot‑cli.                     |
| **Fallback Queue** | RocksDB store buffering events until outbox available.       |
| **Notebook**       | Folder under `~/blink/notebooks` containing notes & indices. |
