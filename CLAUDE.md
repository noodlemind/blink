# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Essential Commands

- **Build**: `npm run build` - Compiles TypeScript to JavaScript
- **Test**: `npm test` - Runs Jest test suite with coverage
- **Lint**: `npm run lint` - Runs ESLint on TypeScript files in src/
- **Format**: `npm run format` - Formats code with Prettier
- **Single test**: `npm test -- --testNamePattern="test name"` or `npm test path/to/test.test.ts`

## Project Architecture

Blink is a CLI note-taking tool built with oclif framework. The architecture follows these key patterns:

### Core Services (Singleton Pattern)
- `ConfigService` - Manages user configuration (~/blink/config.json), loads active notebook setting
- `PathService` - Resolves all file paths, handles BLINK_HOME environment variable
- `DailyFileResolver` - Creates and manages daily markdown files (YYYY-MM-DD.md format)

### File Structure
```
~/blink/
├── notebooks/
│   └── active/           # default notebook
│       └── 2025-06-11.md # daily files
├── config.json           # user preferences
```

### Quick Capture Flow
The core feature follows this path:
1. Command (`src/commands/quick.ts`) parses CLI arguments
2. `quickCapture()` function (`src/core/quick.ts`) handles the note
3. `DailyFileResolver.today()` gets/creates today's file
4. Note is appended with timestamp format "HH:MM notetext"

### Key Implementation Details
- Uses ES modules (`"type": "module"` in package.json)
- TypeScript compilation target configured in tsconfig.json
- Services use singleton pattern with static `instance` getters
- File operations are synchronous for simplicity
- Cross-platform path handling via Node.js path module

### Test Structure
Tests mirror src/ structure and use Jest with ts-jest. Coverage requirement is enforced in CI.

## Development Notes

- Entry point: `src/index.ts` exports oclif run function and core modules
- Binary entry: `bin/run` (configured in package.json)
- Environment: Supports BLINK_HOME override for testing/custom installs
- Error handling: Uses simple console.log with checkmark (✓) for success feedback