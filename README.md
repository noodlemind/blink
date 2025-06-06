# Blink – Ambient CLI Note‑Taking Tool

## 1. Product Overview

Blink is a keyboard‑first, text‑only CLI that lets you capture ideas in a blink, organise them with backlinks & tags, and keep everything in plain‑text Markdown files on your local drive.  It is deliberately offline‑first and minimal, yet extensible through a future plugin system (voice, AI, sync).

---

## 2. Design Principles

1. **Instant Utility** – one command, idea captured.
2. **Invisible Complexity** – defaults are sane; power lies behind simple flags.
3. **Quiet Aesthetics** (Ive) – terse output, soft colours, no banners.
4. **Less, but Better** (Rams) – every feature must remove friction, not add options.
5. **Future‑Proof Plain Text** – Markdown + ISO filenames = readable in 20 years.

---

## 3. Core Functionality (v1)

| Area                   | Behaviour                                               | Commands                           |
| ---------------------- | ------------------------------------------------------- | ---------------------------------- |
| **Quick Capture**      | Single‑line append straight to today’s note.            | `blink <text…>`                    |
| **Block Capture**      | Multiline via `$EDITOR` or heredoc.                     | `blink block`                      |
| **Session Capture**    | Buffered meeting/session notes (`start /end`).          | `blink meet start`, `/end`         |
| **Templates**          | Markdown templates with `{{placeholders}}`.             | `blink template use <name>`        |
| **Backlinks & Tags**   | Auto‑extract `[[links]]` & `#tags`, store JSON indices. | *internal*                         |
| **Search**             | Regex / fuzzy search in active notebook.                | `blink search <query>`             |
| **Archive / Notebook** | Move old notes to an archive folder.                    | `blink archive`, `blink notebooks` |
| **Recovery**           | Unfinished session buffers offered for resume.          | auto on launch                     |
| **Concurrency Lock**   | Atomic append across windows.                           | *internal*                         |
| **Help & Docs**        | Conversational `--help` with examples.                  | `blink --help`                     |

---

## 4. File Layout

```text
~/blink/
├── notebooks/
│   ├── active/            # default context
│   │   ├── 2025-06-05.md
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

## 5. Capture Modes

### 5.1 Quick

* Alias: **default** – any free‑text argument becomes a quick note.
* Output: `✓ added to 2025-06-05.md`.

### 5.2 Block

* Opens editor defined by `$EDITOR`; on save, content is appended.
* Extract links & tags post‑save.

### 5.3 Session

* Commands: `blink meet start <title>` → raw mode buffer.
* Slash helpers inside buffer: `/todo`, `/tag`, `/link`, `/end`, `/cancel`.
* On `/end`, header `### 📝 <title> (10:02–10:55)` inserted above body.

---

## 6. Templates

* Stored as Markdown with Handlebars placeholders.
* Required placeholder: `{{title}}`; all others optional.
* CLI prompts for missing fields with **inquirer**.
* User may create new template: `blink template new <name>`.

---

## 7. Index Strategy

* `Index` interface abstracts storage.
* **Default** implementation: JSON flushed at shutdown.
* Future flag `--index sqlite` can drop in without API change.

---

## 8. Archive Rotation

* `blink archive --before <date>` moves matching notes & indices to `notebooks/<slug>/`.
* `blink use <slug>` switches active notebook.

---

## 9. CLI Aesthetics

* 80‑col soft grey headings, unicode bullets.
* Only one‑line success ticks; verbose behind `-v`.
* Errors wrapped: `✗ could not acquire file lock (is another blink writing?)`.

---

## 10. Future Extensions (v2+)

* Voice pipe (`blink voice | blink`) – plugin.
* AI summariser (`blink summary <note>`) – plugin.
* Graph view export via `mermaid-cli`.

---

## 11. Task Breakdown – Implementation‑Ready

*(Each task includes explicit file paths, function signatures, and test expectations so that an autonomous agent like OpenAI Codex can code & verify the work without additional guidance.)*

> **Folder convention**: `src/` for runtime, `test/` for Jest specs, `bin/run` is oclif bootstrap.  All TypeScript files use ES modules.

### 11.1 Bootstrap & Tooling

**Feature F‑0: Project Scaffold ✔**

| Task‑ID   | Description                                                         | Deliverables                                               |
| --------- | ------------------------------------------------------------------- | ---------------------------------------------------------- |
| **T‑0.1** | Initialise oclif TS project `@clype/blink`.                         | `package.json`, `tsconfig.json`, `bin/run`, `src/index.ts` |
| **T‑0.2** | Configure ESLint + Prettier with Airbnb base.                       | `.eslintrc.cjs`, `.prettierrc`                             |
| **T‑0.3** | Add Jest w/ ts‑jest + 100 % coverage gate.                          | `jest.config.ts`, GitHub Action fails if `<90 %`           |
| **T‑0.4** | GitHub Actions matrix: ubuntu‑latest, macos‑latest, windows‑latest. | `.github/workflows/ci.yml`                                 |

### 11.2 Runtime Foundation

**Feature F‑1: Config & Paths**

| Task‑ID   | Description                                                                  | Implementation hints                                | Tests                                                             |
| --------- | ---------------------------------------------------------------------------- | --------------------------------------------------- | ----------------------------------------------------------------- |
| **T‑1.1** | `ConfigService` (singleton) loads `~/blink/config.json` or returns defaults. | `src/core/config.ts` export `interface UserConfig`. | Mock FS → missing file returns defaults.                          |
| **T‑1.2** | `PathService` resolves notebook dirs (`active/`, `archive/…`).               | `src/core/paths.ts`                                 | Unit: paths join correctly per OS.                                |
| **T‑1.3** | `init()` bootstrap creates folder tree on first run.                         | Called from `bin/run` pre‑hook.                     | Integration: run in tmp dir ⇒ folders exist, banner printed once. |

### 11.3 Capture Modes

**Feature F‑2: Quick Capture**

| Task‑ID   | Steps                                                                                                    | Code outline                                           |
| --------- | -------------------------------------------------------------------------------------------------------- | ------------------------------------------------------ |
| **T‑2.1** | CLI arg parser maps free‑text into `noteBody: string`.                                                   | Commander parse in `src/commands/quick.ts`             |
| **T‑2.2** | `DailyFileResolver.today(): string` returns `YYYY-MM-DD.md` path (create if absent with `# 2025-06-05`). | `src/core/daily.ts`                                    |
| **T‑2.3** | Acquire append lock via `proper-lockfile`.                                                               | `withFileLock(file, fn)` helper.                       |
| **T‑2.4** | Append timestamped line `HH:mm text`.                                                                    | Use `Date.toLocaleTimeString('en-US',{hour12:false})`. |
| **T‑2.5** | Invoke `LinkTagExtractor.extract(body)` → returns `{links,tags}`.                                        | `src/core/extract.ts`                                  |
| **T‑2.6** | Update `backlinks.json`, `tags.json` via `IndexJSON`.                                                    | `src/index/json.ts`                                    |
| **T‑2.7** | Print "✓ note added to …"                                                                                | grey colour via `chalk`                                |
| **T‑2.8** | **Tests**:                                                                                               |                                                        |

1. Append creates file if absent.
2. `[[Foo]]` produces backlink entry.
3. Lock prevents race (simulate with two async writes). |

**Feature F‑3: Block Capture**

| Task‑ID   | Steps                                                                     |
| --------- | ------------------------------------------------------------------------- |
| **T‑3.1** | If stdin is a TTY → launch `$EDITOR` on temp file; else read piped stdin. |
| **T‑3.2** | On save, repeat T‑2.3 → T‑2.7 for multiline body.                         |
| **T‑3.3** | Tests: editor mocked; heredoc pipe captured; ensure newlines preserved.   |

**Feature F‑4: Session / Meeting**

| Task‑ID   | Steps                                                                                            |
| --------- | ------------------------------------------------------------------------------------------------ |
| **T‑4.1** | `blink meet start <title>` creates in‑mem buffer `SessionContext` (stored in process singleton). |
| **T‑4.2** | Raw‑mode readline loop; recognise `/end`, `/cancel`, `/todo`, `/tag`, `/link`.                   |
| **T‑4.3** | On `/end`, compute header with start/end timestamps, write block via T‑2 flow.                   |
| **T‑4.4** | On unexpected exit, write `.buf` file in `recovery/`; next launch prompt.                        |
| **T‑4.5** | Tests: happy path write, cancel, crash recovery (simulate `process.kill`).                       |

### 11.4 Templates

| Task‑ID   | Detail                                                                                                               |
| --------- | -------------------------------------------------------------------------------------------------------------------- |
| **T‑5.1** | `TemplateService.loadAll()` reads `.md` files in `templates/` + user folder.                                         |
| **T‑5.2** | `blink template list` prints names & description (first comment line).                                               |
| **T‑5.3** | `blink template use <name> [args]` collects missing placeholders with **inquirer**, renders via Handlebars, appends. |
| **T‑5.4** | `blink template new <name>` copies `template.stub.md` and opens `$EDITOR`.                                           |
| **T‑5.5** | Tests: placeholder injection, interactive mock, unknown template error.                                              |

### 11.5 Indexing

| Task‑ID   | Detail                                                                                |
| --------- | ------------------------------------------------------------------------------------- |
| **T‑6.1** | Implement `JsonIndex` with contract `addLink(src,dst)`, `addTag(note,tag)`, `query…`. |
| **T‑6.2** | File writes are atomic (temp + rename).                                               |
| **T‑6.3** | Tests: backlink round‑trip, tag queries, corrupted json auto‑repair.                  |

### 11.6 Search

| Task‑ID   | Detail                                                                |
| --------- | --------------------------------------------------------------------- |
| **T‑7.1** | `blink search <query>` uses `ripgrep` if present else JS stream scan. |
| **T‑7.2** | Flags: `--date`, `--tag`, `--regex`, `--json`.                        |
| **T‑7.3** | Tests: date filter, tag filter, stream fallback path.                 |

### 11.7 Archive / Notebook Rotation

| Task‑ID   | Detail                                                                                |
| --------- | ------------------------------------------------------------------------------------- |
| **T‑8.1** | `blink archive --before <date> --name <slug>` moves note files + indices inside lock. |
| **T‑8.2** | `blink notebooks` lists folders with note counts, last modified.                      |
| **T‑8.3** | `blink use <slug>` updates config and env var `BLINK_NOTEBOOK=<slug>`.                |
| **T‑8.4** | Tests: dry‑run, force overwrite, config persistence.                                  |

### 11.8 Concurrency & Recovery

| Task‑ID   | Detail                                                                                                    |
| --------- | --------------------------------------------------------------------------------------------------------- |
| **T‑9.1** | `withFileLock` wrapper (UNIX flock + Win32 mutex).                                                        |
| **T‑9.2** | Unit test: spawn two child procs concurrently writing 10 lines each; assert interleaving order preserved. |
| **T‑9.3** | Recovery scanner on startup detects `.buf` files >TTL, prompts user.                                      |

### 11.9 Help, UX, Aesthetics

| Task‑ID    | Detail                                                               |
| ---------- | -------------------------------------------------------------------- |
| **T‑10.1** | Rewrite auto‑generated help to narrative examples first.             |
| **T‑10.2** | `ErrorHandler` wrapper: prints single‑line msg; `-v` includes stack. |
| **T‑10.3** | Success tick & colour utilities in `src/ui/`.                        |
| **T‑10.4** | Snapshot tests for help output.                                      |

### 11.10 Distribution

| Task‑ID    | Detail                                                                        |
| ---------- | ----------------------------------------------------------------------------- |
| **T‑11.1** | `npm version` + `npm publish` GitHub Action on tagged commit.                 |
| **T‑11.2** | `goreleaser.yaml` builds pkg single‑binary for macOS/Linux/Win, Homebrew tap. |

---

## 12. Acceptance Criteria

Blink v1 is considered **complete** only when every point below is satisfied **and verified by CI**:

1. **Cross‑platform parity** – All commands run without error on macOS (Intel+Apple Silicon), Ubuntu LTS, and Windows 10/11 PowerShell.
2. **Performance** – A single quick‑capture append completes in **< 50 ms** (measured on 2019 MacBook Pro, Node 20, notebook with 10 k notes).
3. **Reliability** – No unhandled promise rejections; process exits non‑zero on failure with a human‑readable error.
4. **Data integrity** – Simultaneous writes from two Node processes never corrupt the daily note or JSON indices (tested in **T‑9.2**).
5. **Coverage** – Jest coverage ≥ 90 % lines & ≥ 85 % branches, enforced in CI.
6. **Idempotent bootstrap** – Running Blink twice in a clean directory does not duplicate banner messages or recreate files.
7. **Archival rotation** – `blink archive --before` moves > 5 k files in < 30 s and leaves active notebook functional.
8. **Help UX** – `blink --help` and each sub‑command `--help` show at least one concrete example.
9. **No global pollution** – Blink writes only inside `~/blink` (or `BLINK_HOME` override) and spawns no background daemons.
10. **Clean uninstall** – Deleting `~/blink` and the npm global package leaves no processes or shell‑rc changes.

---

## 13. Glossary

* **Note** – A block of markdown in a daily file.
* **Session** – Buffered capture mode (meeting) tied to one terminal process.
* **Notebook** – A folder under `~/blink/notebooks` containing notes and indices.
