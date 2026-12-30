# Interactive TUI Composer & REPL

## Sub-features
- Full-screen home by default (`Screen`): today's entries, scheduled tasks, carryover, and recent notes at launch; `--inline`, `BLINK_INLINE=1`, or `TERM=dumb` keep it in the shell
- Open-right rail composer (`FrameRenderer`, DEC Mode 2026 + OSC 133, `NO_COLOR`)
- Supported `SLASH_COMMANDS`: `/today` (`/today all`), `/day`, `/page` (live auto-suggest + `/p`), `/search`, `/tasks`, `/links`, `/notes`, `/notebooks` (aliases `/nb`, `/notebook`, `/settings`, `/dashboard`; `/nb <name>` switches directly while `/notebooks <q>` filters the dashboard), `/done`, `/meet`, `/edit`, `/undo`, `/back`, `/forward`, `/web`, `/clear`, `/help`, `/quit`
- Supported `MEET_SLASH_COMMANDS` inside `/meet` sessions: `/notes`, `/prep`, `/todo`, `/connect`, `/undo`, `/redo`, `/clear`, `/end`, `/cancel`, `/help`
- Live natural-language date & recurrence preview (`today`, `tomorrow`, `next week`, etc.) across tasks and plain notes in `Today`/`Day`/`Zoom`/`Node`/`Meeting` (`Esc` keeps literal)
- Inline edit (`↑` on empty), bullet nesting/zoom (`Tab`/`Shift+Tab`, `/zoom`), and `/connect`
- Scoped panels (`ScopeKind::{Tasks, Links, Notes, Notebooks}`) and live notebook switching (`/nb <name>`)

## Owning files
- `blink/src/cli/composer.rs`
- `blink/src/cli/screen.rs`
- `blink/src/cli/clipboard.rs`
- `blink/src/cli/composer/render.rs`
- `blink/src/cli/composer/scope.rs`
- `blink/src/cli/composer/tty.rs`
- `blink/src/cli/repl.rs`
- `blink/src/cli/repl/commands.rs`
- `blink/src/cli/repl/editor.rs`
- `blink/src/cli/repl/meeting.rs`
- `blink/src/cli/repl/scope.rs`
- `blink/src/cli/repl/state.rs`
- `blink/src/adapters/dates.rs`
- `scripts/verify-pty.py`
- `scripts/verify-windows-console.py` (Windows CI)

## How to reach it
Launch `blink` with zero arguments on an interactive TTY (or `python3 scripts/verify-pty.py`), or drive piped stdin commands in tests via `run_repl_with_io`.

## Driving it
```bash
cargo test -p blink --test composer_state_model
cargo test -p blink --test repl
cargo test -p blink scope_state_machine_fuzzer
python3 scripts/verify-pty.py
```

## Invariants
- Full screen, the input line's row is the same whatever menu or panel is open; only a multi-line draft moves it. Command output replaces the view, except one-line results (shown as a notice) and meetings (appended).
- `Screen` drops every escape sequence except colours, so note text cannot move the cursor or change terminal state.
- The alternate screen is left exactly once on quit, `SIGTERM`/`SIGHUP`, panic, and while an external editor runs. Terminal scrollback is never erased (`\x1b[3J`).
- `ComposerState::set_mode` clears stale `picker_kind`, `wiki_items`, `live_matches`, inline-edit, and defer state when switching views, while `OpenEditor` (`Ctrl+G`) clears `ReplState::pending_edit` / `edit_cursor`.
- Jumping via `/today`, `/day`, `/page`, `/note`, or entering/exiting a Scope clears `zoom_stack`; switching notebooks clears the filter buffer before returning to `Today`.
- Scope hotkeys (`Ctrl+R`, `Ctrl+S`, `Ctrl+T`, `Ctrl+X`) yield whenever `popup_open` is true, and `ScopeKind::Tasks` rejects empty `[ ]`/`[]` captures.
- Non-`Tasks` scopes (`Links`, `Notes`, `Notebooks`) never trigger natural-date rewriting on filter input, and trailing `/meet` is rewritten before date conversion.
- `/page` has `takes_args: true`, opens `LinkPickerKind::Page`, auto-suggests on `/page `, completes on `Tab`, and submits `/page <title>` on `Enter`.
- `/today` displays full day entries plus up to 10 carryover items, refreshes `state.last_todos`, and prints `nav:` whenever entries, scheduled items, or carryover exist; `/today all` shows all carryover without truncation.
- `/nb` / `/notebooks` / `/settings` displays `home`, `active`, notebook list, `indexed`, and `cache`, and switches or creates validated notebooks cleanly.

## Gotchas
- Dragging selects from the rows on screen and copies on release (`clipboard.rs`: the platform's tool plus OSC 52), because mouse reporting takes over the terminal's own selection.
- Mouse reporting is on in full screen because terminals otherwise send the wheel as arrow keys, and `↑` on an empty prompt opens the last note for editing.
- In interactive TTY raw mode (`blink/src/cli/composer/tty.rs`), `decode_escape` uses a `25ms` (`read_timeout(25)`) timeout to disambiguate standalone `Esc` from `Alt+...` / CSI sequences; sending `\x1b` (`Esc`) back-to-back with `\r` within `25ms` is interpreted as `Alt+Enter` (`KeyEvent::Newline`), so wait for the rendered UI marker before pressing `\r` in PTY scripts.
- Wait for `composer.picker_kind != Some(LinkPickerKind::Page)` guard in `repl.rs` so `sync_focus` does not immediately wipe an opened `/page ` picker.
