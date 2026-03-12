import * as fs from 'fs';
import * as path from 'path';

export type StartupMode =
  | 'command'
  | 'prompt'
  | 'quick'
  | 'pipe'
  | 'error';

export interface StartupAction {
  mode: StartupMode;
  noteText?: string;
  error?: string;
}

const BUILTIN_COMMANDS = new Set([
  'help',
  '--help',
  '-h',
  'version',
  '--version',
  '-v',
]);

export function readCommandNames(commandsDir: string): Set<string> {
  if (!fs.existsSync(commandsDir)) {
    return new Set(BUILTIN_COMMANDS);
  }

  const names = fs
    .readdirSync(commandsDir)
    .filter((entry) => entry.endsWith('.ts') || entry.endsWith('.js'))
    .map((entry) => path.basename(entry, path.extname(entry)));

  return new Set([...BUILTIN_COMMANDS, ...names]);
}

export function resolveStartupAction(
  argv: string[],
  stdinIsTTY: boolean,
  stdoutIsTTY: boolean,
  commandNames: Set<string>,
): StartupAction {
  if (argv.length === 0) {
    if (stdinIsTTY && stdoutIsTTY) {
      return { mode: 'prompt' };
    }

    if (!stdinIsTTY) {
      return { mode: 'pipe' };
    }

    return {
      mode: 'error',
      error: 'interactive prompt requires a TTY',
    };
  }

  const [firstArg] = argv;
  if (firstArg.startsWith('-') || commandNames.has(firstArg)) {
    return { mode: 'command' };
  }

  if (!stdinIsTTY) {
    return {
      mode: 'error',
      error: 'cannot combine bare note arguments with piped stdin',
    };
  }

  return {
    mode: 'quick',
    noteText: argv.join(' '),
  };
}
