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

const BUILTIN_FLAGS = new Set(['--help', '-h', '--version', '-v']);
const EXACT_COMMANDS = new Set(['block', 'flush']);
const SUBCOMMAND_COMMANDS = new Map([
  ['meet', new Set(['start'])],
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
  // Only route forms that are unambiguously commands. Bare-note capture should
  // win when the first token could reasonably be note text.
  if (BUILTIN_FLAGS.has(firstArg) && argv.length === 1) {
    return { mode: 'command' };
  }

  if (
    !firstArg.startsWith('-')
    && commandNames.has(firstArg)
    && (
      (EXACT_COMMANDS.has(firstArg) && argv.length === 1)
      || Boolean(
        argv[1]
        && SUBCOMMAND_COMMANDS.get(firstArg)?.has(argv[1]),
      )
    )
  ) {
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
