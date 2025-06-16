# Blink Task Planning Document

## Overview
This document provides a comprehensive task planning guide for the Blink CLI note-taking tool, covering features F-3 through F-14. Each feature includes detailed tasks with implementation steps, acceptance criteria, and dependencies based on both the README.md specifications and GitHub issues.

---

## Feature F-3: Block Capture

### T-3.1: Editor/Stdin Block Capture
**Status**: Open  
**Issue**: Not yet created

#### Implementation Steps:
1. Create `src/commands/block.ts` with oclif command structure
2. Implement `isInteractive()` check for stdin TTY detection
3. If TTY: launch `$EDITOR` (fallback to vim/nano/notepad)
4. If piped: read from stdin using Node.js streams
5. Parse captured content for links and tags
6. Reuse quick capture pipeline from F-2 for atomic append

#### Acceptance Criteria:
- AC #1: Cross-platform parity (works on macOS, Linux, Windows)
- AC #3: Reliability (graceful handling of editor errors)
- AC #4: Data integrity (atomic writes)

#### Dependencies:
- Requires F-2 (Quick Capture) pipeline for append functionality

---

### T-3.2: Block Save Pipeline
**Status**: Open  
**Issue**: Not yet created

#### Implementation Steps:
1. Create `blockCapture()` function in `src/core/block.ts`
2. Extract multiline content from editor or stdin
3. Parse content for `[[links]]` and `#tags`
4. Call `inboxAppend()` with full block content
5. Update indices atomically

#### Acceptance Criteria:
- AC #4: Data integrity (concurrent write safety)
- AC #3: Reliability (no data loss on failure)

#### Dependencies:
- Depends on T-2.9 (inboxAppend utility)
- Depends on F-6 (Indexing) for link/tag extraction

---

### T-3.3: Block Capture Tests
**Status**: Open  
**Issue**: Not yet created

#### Implementation Steps:
1. Create `test/commands/block.test.ts`
2. Mock editor launch with temp file
3. Test heredoc pipe input: `echo "content" | blink block`
4. Verify newline preservation in multiline content
5. Test error scenarios (editor crash, invalid input)

#### Acceptance Criteria:
- AC #5: Coverage ≥ 90% lines
- AC #3: Reliability testing

#### Dependencies:
- Depends on T-3.1 and T-3.2

---

## Feature F-4: Session/Meeting Capture

### T-4.1: Session Context Creation
**Status**: Open  
**Issue**: Not yet created

#### Implementation Steps:
1. Create `src/commands/meet.ts` with `start` subcommand
2. Implement `SessionContext` class in `src/core/session.ts`
3. Store session metadata: title, start time, buffer array
4. Create in-memory buffer for accumulating lines
5. Set up raw-mode readline interface

#### Acceptance Criteria:
- AC #1: Cross-platform parity
- AC #3: Reliability (session state management)

#### Dependencies:
- None (foundation for session feature)

---

### T-4.2: Raw-mode Slash Commands
**Status**: Open  
**Issue**: Not yet created

#### Implementation Steps:
1. Implement readline interface in raw mode
2. Create slash command parser for:
   - `/end` - finalize and save session
   - `/cancel` - discard session
   - `/todo` - mark line as todo item
   - `/tag <name>` - add tag to current line
   - `/link [[target]]` - create backlink
3. Buffer all input until `/end` or `/cancel`
4. Display current buffer status

#### Acceptance Criteria:
- AC #1: Cross-platform parity (readline on all OS)
- AC #3: Reliability (command parsing)

#### Dependencies:
- Depends on T-4.1 (SessionContext)

---

### T-4.3: Session Save with Header
**Status**: Open  
**Issue**: Not yet created

#### Implementation Steps:
1. On `/end`, compute session duration
2. Generate header: `### 📝 <title> (HH:MM-HH:MM)`
3. Concatenate header + buffered content
4. Call `inboxAppend()` to save atomically
5. Clear session context

#### Acceptance Criteria:
- AC #4: Data integrity (atomic save)
- AC #3: Reliability (no data loss)

#### Dependencies:
- Depends on T-4.2 (command handling)
- Depends on T-2.9 (inboxAppend)

---

### T-4.4: Crash Recovery Buffer
**Status**: Open  
**Issue**: Not yet created

#### Implementation Steps:
1. On session start, create `.buf` file in `~/blink/recovery/`
2. Write session state after each line
3. On crash, detect `.buf` files on next launch
4. Prompt user to recover or discard
5. Clean up after successful recovery

#### Acceptance Criteria:
- AC #3: Reliability (crash recovery)
- AC #4: Data integrity (no session loss)

#### Dependencies:
- Depends on T-4.1 (SessionContext)
- Related to T-9.3 (recovery scanner)

---

### T-4.5: Session Tests
**Status**: Open  
**Issue**: Not yet created

#### Implementation Steps:
1. Create `test/commands/meet.test.ts`
2. Test happy path: start → input → /end
3. Test cancel flow: start → input → /cancel
4. Test crash recovery with mock .buf file
5. Test slash command parsing

#### Acceptance Criteria:
- AC #5: Coverage ≥ 90% lines

#### Dependencies:
- Depends on T-4.1 through T-4.4

---

## Feature F-5: Templates

### T-5.1: Template Service Implementation
**Status**: Open  
**Issue**: Not yet created

#### Implementation Steps:
1. Create `src/core/template.ts` with `TemplateService` class
2. Implement `loadAll()` to scan `~/blink/templates/*.md`
3. Parse frontmatter for template metadata
4. Cache loaded templates in memory
5. Support Handlebars syntax for placeholders

#### Acceptance Criteria:
- AC #1: Cross-platform parity
- AC #3: Reliability (graceful missing template handling)

#### Dependencies:
- None (foundation for templates)

---

### T-5.2: Template List Command
**Status**: Open  
**Issue**: Not yet created

#### Implementation Steps:
1. Create `src/commands/template.ts` with `list` subcommand
2. Call `TemplateService.loadAll()`
3. Display table with name, description, last modified
4. Format output with consistent spacing
5. Handle empty template directory

#### Acceptance Criteria:
- AC #8: Help UX (clear template descriptions)
- AC #3: Reliability

#### Dependencies:
- Depends on T-5.1 (TemplateService)

---

### T-5.3: Template Use with Inquirer
**Status**: Open  
**Issue**: Not yet created

#### Implementation Steps:
1. Add `use` subcommand to template command
2. Load specified template by name
3. Extract Handlebars placeholders
4. Use inquirer to prompt for each placeholder
5. Render template with provided values
6. Append rendered content via `inboxAppend()`

#### Acceptance Criteria:
- AC #1: Cross-platform parity (inquirer on all OS)
- AC #3: Reliability (validation of inputs)

#### Dependencies:
- Depends on T-5.1 (TemplateService)
- Depends on T-2.9 (inboxAppend)

---

### T-5.4: Template Creation
**Status**: Open  
**Issue**: Not yet created

#### Implementation Steps:
1. Add `new` subcommand to template command
2. Create stub template with example placeholders
3. Save to `~/blink/templates/<name>.md`
4. Launch `$EDITOR` to customize
5. Validate template syntax on save

#### Acceptance Criteria:
- AC #1: Cross-platform parity
- AC #3: Reliability (template validation)

#### Dependencies:
- Depends on T-5.1 (TemplateService)

---

### T-5.5: Template Tests
**Status**: Open  
**Issue**: #29

#### Implementation Steps:
1. Create `test/core/template.test.ts`
2. Test Handlebars placeholder injection
3. Mock inquirer interactions
4. Test missing/malformed templates
5. Test template listing with various states

#### Acceptance Criteria:
- AC #5: Coverage ≥ 90% lines

#### Dependencies:
- Depends on T-5.1 through T-5.4

---

## Feature F-6: Indexing

### T-6.1: JsonIndex Implementation
**Status**: Open  
**Issue**: #30

#### Implementation Steps:
1. Create `src/core/index.ts` with `JsonIndex` class
2. Methods:
   - `addLink(from: string, to: string)`
   - `addTag(file: string, tag: string)`
   - `queryBacklinks(target: string): string[]`
   - `queryTags(tag: string): string[]`
3. Store as JSON for simplicity and debuggability
4. Support bidirectional link tracking
5. Maintain tag frequency counts

#### Acceptance Criteria:
- AC #3: Reliability (index consistency)
- AC #4: Data integrity (atomic updates)
- AC #6: Idempotent bootstrap

#### Dependencies:
- None (foundation for indexing)

---

### T-6.2: Atomic Index Writes
**Status**: Open  
**Issue**: #31

#### Implementation Steps:
1. Implement `writeAtomic()` utility
2. Write to temp file with unique name
3. Use `fs.rename()` for atomic operation
4. Handle platform differences (Windows vs Unix)
5. Ensure no data loss on crash

#### Acceptance Criteria:
- AC #3: Reliability (no corruption)
- AC #4: Data integrity (atomic operations)

#### Dependencies:
- Depends on T-6.1 (JsonIndex)

---

### T-6.3: Index Tests
**Status**: Open  
**Issue**: #32

#### Implementation Steps:
1. Create `test/core/index.test.ts`
2. Test bidirectional link tracking
3. Test tag frequency queries
4. Test index auto-repair on corruption
5. Test concurrent access scenarios

#### Acceptance Criteria:
- AC #5: Coverage ≥ 90% lines

#### Dependencies:
- Depends on T-6.1 and T-6.2

---

## Feature F-7: Search

### T-7.1: Search with Ripgrep Fallback
**Status**: Open  
**Issue**: #33

#### Implementation Steps:
1. Create `src/commands/search.ts`
2. Check for ripgrep (`rg`) availability
3. If available: use rg for fast searching
4. If not: implement Node.js stream-based search
5. Search across all notes in active notebook
6. Display results with file:line format

#### Acceptance Criteria:
- AC #1: Cross-platform parity
- AC #3: Reliability (graceful fallback)

#### Dependencies:
- None (foundation for search)

---

### T-7.2: Search Flags
**Status**: Open  
**Issue**: #34

#### Implementation Steps:
1. Add flag parsing to search command:
   - `--date <range>`: Filter by date range
   - `--tag <name>`: Filter by specific tags
   - `--regex`: Enable regex mode
   - `--json`: Output results as JSON
2. Combine filters with AND logic
3. Format output based on flags

#### Acceptance Criteria:
- AC #1: Cross-platform parity
- AC #3: Reliability (filter accuracy)

#### Dependencies:
- Depends on T-7.1 (basic search)

---

### T-7.3: Search Tests
**Status**: Open  
**Issue**: #35

#### Implementation Steps:
1. Create `test/commands/search.test.ts`
2. Test date range filtering
3. Test tag filtering
4. Test regex patterns
5. Test ripgrep fallback behavior
6. Test JSON output format

#### Acceptance Criteria:
- AC #5: Coverage ≥ 90% lines

#### Dependencies:
- Depends on T-7.1 and T-7.2

---

## Feature F-8: Archive/Notebook Rotation

### T-8.1: Archive Command
**Status**: Open  
**Issue**: #36

#### Implementation Steps:
1. Create `src/commands/archive.ts`
2. Parse `--before <date>` and `--name <slug>` flags
3. Find all notes older than specified date
4. Move notes and indices to `notebooks/<slug>/`
5. Handle 5k+ files efficiently with streaming
6. Update active notebook indices

#### Acceptance Criteria:
- AC #1: Cross-platform parity
- AC #3: Reliability (no data loss)
- AC #4: Data integrity (atomic moves)
- AC #7: Archival rotation (< 30s for 5k files)
- AC #9: No global pollution

#### Dependencies:
- None (foundation for archival)

---

### T-8.2: Notebook List Command
**Status**: Open  
**Issue**: #37

#### Implementation Steps:
1. Create notebooks subcommand
2. Scan `~/blink/notebooks/` directory
3. Count notes in each notebook
4. Get last modified timestamp
5. Display as formatted table
6. Indicate active notebook

#### Acceptance Criteria:
- AC #1: Cross-platform parity
- AC #3: Reliability
- AC #9: No global pollution

#### Dependencies:
- None

---

### T-8.3: Notebook Switch Command
**Status**: Open  
**Issue**: #38

#### Implementation Steps:
1. Create `use` subcommand
2. Validate notebook exists
3. Update `config.json` with new active notebook
4. Set `BLINK_ACTIVE_NOTEBOOK` env var
5. Show confirmation message

#### Acceptance Criteria:
- AC #1: Cross-platform parity
- AC #3: Reliability (validation)
- AC #9: No global pollution

#### Dependencies:
- None

---

### T-8.4: Archive Tests
**Status**: Open  
**Issue**: #39

#### Implementation Steps:
1. Create `test/commands/archive.test.ts`
2. Test `--dry-run` flag behavior
3. Test `--force` overwrite scenarios
4. Test config persistence
5. Test large file move performance

#### Acceptance Criteria:
- AC #5: Coverage ≥ 90% lines

#### Dependencies:
- Depends on T-8.1, T-8.2, T-8.3

---

## Feature F-9: Concurrency & Recovery

### T-9.1: File Lock Wrapper
**Status**: Open  
**Issue**: #40

#### Implementation Steps:
1. Create `src/core/lock.ts`
2. Implement `withFileLock()` wrapper function
3. Use `flock` on Unix systems
4. Use Win32 mutex on Windows
5. Handle lock timeouts gracefully
6. Provide async/await interface

#### Acceptance Criteria:
- AC #1: Cross-platform parity
- AC #3: Reliability (timeout handling)
- AC #4: Data integrity (exclusive access)

#### Dependencies:
- None (foundation for concurrency)

---

### T-9.2: Concurrent Write Test
**Status**: Open  
**Issue**: #41

#### Implementation Steps:
1. Create `test/integration/concurrent.test.ts`
2. Spawn two Node.js processes
3. Both attempt to write simultaneously
4. Verify no data corruption
5. Assert write order is preserved
6. Test with 10+ concurrent processes

#### Acceptance Criteria:
- AC #4: Data integrity (no corruption)
- AC #5: Coverage ≥ 90% lines

#### Dependencies:
- Depends on T-9.1 (file locking)

---

### T-9.3: Recovery Scanner
**Status**: Open  
**Issue**: #42

#### Implementation Steps:
1. Check `~/blink/recovery/` on startup
2. Identify stale `.buf` files
3. Prompt user to recover or discard
4. Parse and restore session state
5. Clean up after recovery

#### Acceptance Criteria:
- AC #3: Reliability (recovery flow)
- AC #4: Data integrity (no data loss)

#### Dependencies:
- Related to T-4.4 (session recovery)

---

## Feature F-10: Help, UX, Aesthetics

### T-10.1: Help Text Rewrite
**Status**: Open  
**Issue**: #43

#### Implementation Steps:
1. Rewrite all `--help` text in narrative style
2. Include concrete examples for each command
3. Keep within 80 columns
4. Use soft grey for headers
5. Follow quiet aesthetics principle

#### Acceptance Criteria:
- AC #8: Help UX (concrete examples)

#### Dependencies:
- None

---

### T-10.2: Error Handler
**Status**: Open  
**Issue**: #44

#### Implementation Steps:
1. Create global error handler in `src/core/error.ts`
2. Single red line for normal errors
3. Full stack trace with `-v` flag
4. Handle different error types
5. Maintain non-zero exit codes

#### Acceptance Criteria:
- AC #3: Reliability (friendly errors)

#### Dependencies:
- None

---

### T-10.3: UI Utilities
**Status**: Open  
**Issue**: #45

#### Implementation Steps:
1. Create `src/ui/` directory
2. Success indicator: single `✔`
3. Soft grey color for headers
4. Red color for errors
5. Respect `NO_COLOR` env var

#### Acceptance Criteria:
- AC #3: Reliability (consistent UI)

#### Dependencies:
- None

---

### T-10.4: Help Snapshot Tests
**Status**: Open  
**Issue**: #46

#### Implementation Steps:
1. Create `test/help.snapshot.test.ts`
2. Snapshot test all `--help` outputs
3. Test main help and all subcommands
4. Verify 80-column formatting
5. Update snapshots when help changes

#### Acceptance Criteria:
- AC #5: Coverage ≥ 90% lines
- AC #8: Help UX

#### Dependencies:
- Depends on T-10.1 (help rewrite)

---

## Feature F-11: Distribution

### T-11.1: NPM Publish Action
**Status**: Open  
**Issue**: #47

#### Implementation Steps:
1. Create `.github/workflows/publish.yml`
2. Trigger on version tags (`v*`)
3. Run full test suite before publish
4. Use npm automation token
5. Publish to npm registry
6. Create GitHub release

#### Acceptance Criteria:
- AC #1: Cross-platform parity

#### Dependencies:
- None

---

### T-11.2: GoReleaser Configuration
**Status**: Open  
**Issue**: #48

#### Implementation Steps:
1. Create `goreleaser.yaml`
2. Configure for Node.js binary packaging
3. Setup Homebrew tap repository
4. Support multiple architectures
5. Include completion scripts

#### Acceptance Criteria:
- AC #1: Cross-platform parity

#### Dependencies:
- None

---

## Feature F-12: Interactive Shell

### T-12.1: Shell Entry Point
**Status**: Open  
**Issue**: #49

#### Implementation Steps:
1. Add shell command to oclif in `src/commands/shell.ts`
2. Make shell default when no args provided
3. Initialize readline interface
4. Show prompt: `blink ▸ `
5. Setup command handling infrastructure

#### Acceptance Criteria:
- AC #1: Cross-platform parity
- AC #2: Performance (shell startup < 300ms)
- AC #3: Reliability

#### Dependencies:
- None (foundation for shell)

---

### T-12.2: Command Router
**Status**: Open  
**Issue**: #50

#### Implementation Steps:
1. Parse slash commands in shell mode
2. Route to appropriate handlers:
   - `/search`: invoke search functionality
   - `/help`: show shell-specific help
   - `/quit`: exit cleanly
3. Handle unknown commands gracefully
4. Support `++` shorthand for quick capture

#### Acceptance Criteria:
- AC #1: Cross-platform parity
- AC #3: Reliability (command parsing)

#### Dependencies:
- Depends on T-12.1 (shell foundation)

---

### T-12.3: Shell History
**Status**: Open  
**Issue**: #51

#### Implementation Steps:
1. Save history to `~/.blink/history`
2. Load history on shell startup
3. Limit history size (1000 lines)
4. Handle missing history file
5. Exclude sensitive commands

#### Acceptance Criteria:
- AC #1: Cross-platform parity
- AC #3: Reliability
- AC #9: No global pollution

#### Dependencies:
- Depends on T-12.1 (shell foundation)

---

### T-12.4: Tab Completion
**Status**: Open  
**Issue**: #52

#### Implementation Steps:
1. Implement readline completer
2. Complete `/commands` on TAB
3. Disable until first TAB (performance)
4. Cycle through options
5. Handle partial matches

#### Acceptance Criteria:
- AC #1: Cross-platform parity
- AC #3: Reliability

#### Dependencies:
- Depends on T-12.1 and T-12.2

---

### T-12.5: Shell Performance Test
**Status**: Open  
**Issue**: #53

#### Implementation Steps:
1. Create performance test in CI
2. Measure time from launch to prompt
3. Run multiple iterations
4. Assert P95 < 300ms
5. Fail build if threshold exceeded

#### Acceptance Criteria:
- AC #2: Performance (shell startup < 300ms)
- AC #5: Coverage ≥ 90% lines

#### Dependencies:
- Depends on T-12.1 (shell foundation)

---

## Feature F-13: Plot-CLI Integration

### T-13.1: Plot Service
**Status**: Open  
**Issue**: #54

#### Implementation Steps:
1. Create `src/core/plot.ts` with `PlotService`
2. Gather statistics from notes and indices
3. Convert to plot-cli JSON schema
4. Support multiple chart types
5. Cache computed statistics

#### Acceptance Criteria:
- AC #1: Cross-platform parity
- AC #3: Reliability

#### Dependencies:
- None (foundation for plotting)

---

### T-13.2: Plot Command
**Status**: Open  
**Issue**: #55

#### Implementation Steps:
1. Create `src/commands/plot.ts`
2. Support chart types:
   - activity-timeline
   - tag-constellations
   - project-radar
   - knowledge-diff
3. Default to ASCII output
4. Use plot-cli for rendering
5. Handle missing data gracefully

#### Acceptance Criteria:
- AC #1: Cross-platform parity
- AC #3: Reliability

#### Dependencies:
- Depends on T-13.1 (PlotService)

---

### T-13.3: Plot Output Flags
**Status**: Open  
**Issue**: #56

#### Implementation Steps:
1. Add output format flags:
   - `--svg`: Generate SVG output
   - `--live`: Launch interactive TUI
2. Pass flags to plot-cli
3. Handle plot-cli errors
4. Support output redirection

#### Acceptance Criteria:
- AC #1: Cross-platform parity
- AC #3: Reliability

#### Dependencies:
- Depends on T-13.1 and T-13.2

---

### T-13.4: Plot Documentation
**Status**: Open  
**Issue**: #57

#### Implementation Steps:
1. Add plot examples to docs
2. Include sample output for each chart
3. Create asciicast demo recording
4. Show both ASCII and SVG outputs
5. Include in `--help` text

#### Acceptance Criteria:
- AC #8: Help UX

#### Dependencies:
- Depends on T-13.1, T-13.2, T-13.3

---

## Feature F-14: Latency Benchmark

### T-14.1: Performance Benchmark
**Status**: Open  
**Issue**: #58

#### Implementation Steps:
1. Create `test/benchmark.ts`
2. Run 100 capture operations
3. Calculate P95 latency
4. Assert < 50ms threshold
5. Include in CI pipeline
6. Generate performance report

#### Acceptance Criteria:
- AC #2: Performance (Quick-capture < 50ms)
- AC #5: Coverage ≥ 90% lines

#### Dependencies:
- None

---

## Execution Order and Dependencies

### Phase 1: Core Features (F-3 to F-5)
1. **F-3 Block Capture**: Foundation for multiline input
2. **F-4 Session/Meeting**: Buffered capture mode
3. **F-5 Templates**: Reusable content structures

### Phase 2: Data Management (F-6 to F-8)
1. **F-6 Indexing**: Required for search and linking
2. **F-7 Search**: Depends on indexing
3. **F-8 Archive/Notebook**: Organization features

### Phase 3: Reliability (F-9 to F-10)
1. **F-9 Concurrency & Recovery**: Data safety
2. **F-10 Help, UX, Aesthetics**: User experience

### Phase 4: Advanced Features (F-11 to F-14)
1. **F-11 Distribution**: Release automation
2. **F-12 Interactive Shell**: Enhanced UX
3. **F-13 Plot Integration**: Visualization
4. **F-14 Latency Benchmark**: Performance validation

## Critical Path Tasks
- T-6.1 (JsonIndex) blocks T-7.1 (Search)
- T-9.1 (File locking) blocks T-9.2 (Concurrent tests)
- T-12.1 (Shell foundation) blocks all other shell tasks
- T-13.1 (PlotService) blocks all plotting features

## Testing Strategy
- Each feature includes dedicated test tasks
- Integration tests for concurrent access (T-9.2)
- Performance tests for latency requirements (T-14.1, T-12.5)
- Snapshot tests for UI consistency (T-10.4)