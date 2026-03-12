import * as fs from 'fs';
import * as readline from 'node:readline';
import { blockCapture, captureBlockInput } from './block';
import DailyFileResolver from './daily';
import PathService from './paths';
import { captureQuickEntry } from './quick';
import {
  SessionContext,
  applySessionLine,
  saveSession,
} from './session';
import {
  createRecoveryFile,
  removeRecoveryFile,
  updateRecoveryFile,
} from './recovery';
import ConfigService from './config';

interface PromptOptions {
  availableCommands: Set<string>;
  input?: NodeJS.ReadStream;
  output?: NodeJS.WriteStream;
  runCli?: (args: string[]) => Promise<unknown>;
}

export interface PromptEntry {
  preview: string;
  text: string;
  time?: string;
}

interface PendingEntry {
  kind: 'note' | 'session' | 'plain';
  preview: string;
  lines: string[];
  time?: string;
}

interface ParsedCommand {
  name: string;
  argText: string;
  args: string[];
}

type HistoryCapableInterface = readline.Interface & { history?: string[] };

function pluralize(count: number, noun: string): string {
  return `${count} ${noun}${count === 1 ? '' : 's'}`;
}

function countMetadata(text: string): string[] {
  const links = Array.from(text.matchAll(/\[\[([^\]]+)\]\]/g)).length;
  const tags = Array.from(text.matchAll(/#([A-Za-z0-9_-]+)/g)).length;
  const parts: string[] = [];

  if (links > 0) {
    parts.push(pluralize(links, 'link'));
  }

  if (tags > 0) {
    parts.push(pluralize(tags, 'tag'));
  }

  return parts;
}

function writeCaptureMessage(
  output: NodeJS.WriteStream,
  text: string,
  suffix?: string,
): void {
  const parts = ['\u2714 captured', ...countMetadata(text)];
  if (suffix) {
    parts.push(suffix);
  }
  output.write(`${parts.join(' \u00b7 ')}\n`);
}

function writeQueuedMessage(output: NodeJS.WriteStream): void {
  output.write('\u2714 queued\n');
}

function historyLines(file: string): string[] {
  if (!fs.existsSync(file)) {
    return [];
  }

  return fs
    .readFileSync(file, 'utf8')
    .split(/\r?\n/)
    .map((line) => line.trimEnd())
    .filter((line) => line.length > 0);
}

function hydrateHistory(rl: readline.Interface): void {
  const lines = historyLines(PathService.instance.historyFile);
  if (lines.length === 0) {
    return;
  }

  const historyAware = rl as HistoryCapableInterface;
  historyAware.history = [...lines].reverse();
}

function persistHistory(rl: readline.Interface): void {
  const file = PathService.instance.historyFile;
  const dir = PathService.instance.state;
  if (!fs.existsSync(dir)) {
    fs.mkdirSync(dir, { recursive: true });
  }

  const historyAware = rl as HistoryCapableInterface;
  const history = (historyAware.history ?? [])
    .slice()
    .reverse()
    .filter((line, index, all) => line.trim().length > 0 && all.indexOf(line) === index);

  fs.writeFileSync(file, history.join('\n'));
}

function ensurePromptHint(output: NodeJS.WriteStream): void {
  const marker = PathService.instance.promptSeenFile;
  if (fs.existsSync(marker)) {
    return;
  }

  fs.mkdirSync(PathService.instance.state, { recursive: true });
  fs.writeFileSync(marker, 'seen\n');
  output.write(
    'Type to capture \u00b7 /today \u00b7 /search \u00b7 /query \u00b7 /meet \u00b7 /help \u00b7 Ctrl+D exits\n',
  );
}

function promptLabel(session: SessionContext | null): string {
  return session ? '\ud83d\uddd2 > ' : 'blink > ';
}

function parseCommand(line: string): ParsedCommand {
  const body = line.slice(1).trim();
  const [name, ...rest] = body.split(/\s+/).filter(Boolean);

  return {
    name: name ?? '',
    argText: rest.join(' '),
    args: rest,
  };
}

export function parseDailyEntries(content: string): PromptEntry[] {
  const lines = content.split(/\r?\n/);
  const bodyLines = lines[0]?.startsWith('# ') ? lines.slice(1) : lines;
  const entries: PromptEntry[] = [];
  let current: PendingEntry | null = null;

  const isSessionHeader = (line: string): RegExpMatchArray | null =>
    line.match(/^### 📝 (.+?) \((\d{2}:\d{2})-(\d{2}:\d{2})\)$/);

  const isTimedNote = (line: string): RegExpMatchArray | null =>
    line.match(/^(\d{2}:\d{2})\s+(.*)$/);

  const isTopLevelStarter = (line: string | undefined): boolean =>
    Boolean(line && (isSessionHeader(line) || isTimedNote(line)));

  const shouldTreatTimedLineAsContinuation = (
    entry: PendingEntry,
    noteTime: string,
    nextLine: string | undefined,
  ): boolean => {
    if (entry.kind === 'plain') {
      return true;
    }

    if (entry.time && noteTime < entry.time) {
      return true;
    }

    if (entry.kind === 'session') {
      return Boolean(
        nextLine
        && nextLine.trim().length > 0
        && !isTopLevelStarter(nextLine),
      );
    }

    return Boolean(
      entry.lines.length > 1
      && nextLine
      && nextLine.trim().length > 0
      && !isTopLevelStarter(nextLine),
    );
  };

  const shouldStartTimedEntry = (
    entry: PendingEntry | null,
    noteTime: string,
    nextLine: string | undefined,
  ): boolean => {
    if (!entry) {
      return true;
    }

    return !shouldTreatTimedLineAsContinuation(entry, noteTime, nextLine);
  };

  const pushCurrent = (): void => {
    if (!current) return;
    const text = current.lines.join('\n').trimEnd();
    if (text.trim().length === 0) {
      current = null;
      return;
    }

    entries.push({
      time: current.time,
      preview: current.preview,
      text,
    });
    current = null;
  };

  bodyLines.forEach((line, index) => {
    const nextLine = bodyLines[index + 1];
    const sessionMatch = isSessionHeader(line);
    const noteMatch = isTimedNote(line);

    if (sessionMatch) {
      pushCurrent();
      current = {
        kind: 'session',
        time: sessionMatch[2],
        preview: sessionMatch[1],
        lines: [line],
      };
      return;
    }

    if (noteMatch && shouldStartTimedEntry(current, noteMatch[1], nextLine)) {
      pushCurrent();
      current = {
        kind: 'note',
        time: noteMatch[1],
        preview: noteMatch[2],
        lines: [line],
      };
      return;
    }

    if (noteMatch && current) {
      current.lines.push(line);
      return;
    }

    if (!current) {
      if (line.trim().length === 0) {
        return;
      }

      current = {
        kind: 'plain',
        preview: line.trim(),
        lines: [line],
      };
      return;
    }

    current.lines.push(line);
  });

  pushCurrent();
  return entries;
}

function todayEntries(): PromptEntry[] {
  const file = DailyFileResolver.today();
  const content = fs.readFileSync(file, 'utf8');
  return parseDailyEntries(content);
}

function printEntries(
  output: NodeJS.WriteStream,
  entries: PromptEntry[],
): void {
  entries.forEach((entry, index) => {
    const timePrefix = entry.time ? `${entry.time} ` : '';
    output.write(`${index + 1}. ${timePrefix}${entry.preview}\n`);
  });
}

function printHelp(
  output: NodeJS.WriteStream,
  availableCommands: Set<string>,
): void {
  const retrieval = [
    '/search <query>',
    '/query <query>',
  ]
    .filter((command) => availableCommands.has(command.slice(1).split(' ')[0]))
    .join(' \u00b7 ');

  const lines = [
    'Type text and press Enter to capture',
    '/block \u00b7 /today \u00b7 /show <n> \u00b7 /meet <title>',
    retrieval.length > 0 ? retrieval : '/search and /query become available when those commands exist',
    '/status \u00b7 /help \u00b7 /quit',
    '//text captures a literal leading slash',
  ];

  output.write(`${lines.join('\n')}\n`);
}

async function forwardCommand(
  output: NodeJS.WriteStream,
  runCli: PromptOptions['runCli'],
  availableCommands: Set<string>,
  name: string,
  args: string[],
): Promise<void> {
  if (!availableCommands.has(name) || !runCli) {
    output.write(`${name} not available in this build\n`);
    return;
  }

  await runCli([name, ...args]);
}

/* eslint-disable no-restricted-syntax, no-continue */
export async function startCapturePrompt(
  options: PromptOptions,
): Promise<void> {
  const input = options.input ?? process.stdin;
  const output = options.output ?? process.stdout;
  const rl = readline.createInterface({
    input,
    output,
    terminal: true,
    historySize: 500,
    removeHistoryDuplicates: true,
  });

  hydrateHistory(rl);
  ensurePromptHint(output);

  let session: SessionContext | null = null;
  let recoveryPath: string | null = null;
  let lastResults: PromptEntry[] = [];
  let exiting = false;

  const refreshPrompt = (): void => {
    rl.setPrompt(promptLabel(session));
    rl.prompt();
  };

  refreshPrompt();

  try {
    for await (const rawLine of rl) {
      const line = rawLine.trimEnd();

      if (session) {
        const result = applySessionLine(session, line);

        if (result.message) {
          output.write(`${result.message}\n`);
        }

        if (recoveryPath) {
          updateRecoveryFile(recoveryPath, session);
        }

        if (result.action === 'end') {
          session.end = new Date();
          await saveSession(session);
          if (recoveryPath) {
            removeRecoveryFile(recoveryPath);
          }
          writeCaptureMessage(output, session.buffer.join('\n'), 'session');
          session = null;
          recoveryPath = null;
        } else if (result.action === 'cancel') {
          if (recoveryPath) {
            removeRecoveryFile(recoveryPath);
          }
          output.write('cancelled\n');
          session = null;
          recoveryPath = null;
        }

        if (!exiting) {
          refreshPrompt();
        }
        continue;
      }

      if (line.trim().length === 0) {
        refreshPrompt();
        continue;
      }

      if (line.startsWith('//')) {
        const result = await captureQuickEntry(line.slice(1));
        if (result.status === 'captured') {
          writeCaptureMessage(output, line.slice(1));
        } else {
          writeQueuedMessage(output);
        }
        refreshPrompt();
        continue;
      }

      if (!line.startsWith('/')) {
        const result = await captureQuickEntry(line);
        if (result.status === 'captured') {
          writeCaptureMessage(output, line);
        } else {
          writeQueuedMessage(output);
        }
        refreshPrompt();
        continue;
      }

      const command = parseCommand(line);

      switch (command.name) {
        case 'block': {
          rl.pause();
          const body = await captureBlockInput(input);
          const noteRef = await blockCapture(body);
          rl.resume();
          if (noteRef) {
            writeCaptureMessage(output, body);
          }
          break;
        }
        case 'today': {
          const entries = todayEntries();
          if (entries.length === 0) {
            output.write('no captures yet\n');
            lastResults = [];
            break;
          }

          const visible =
            command.argText === 'all' ? entries : entries.slice(-10);
          lastResults = visible;
          printEntries(output, visible);
          if (entries.length > visible.length) {
            output.write(`${visible.length} of ${entries.length} shown \u00b7 /today all\n`);
          }
          break;
        }
        case 'show': {
          const index = Number.parseInt(command.args[0] ?? '', 10);
          if (!Number.isInteger(index) || index < 1 || index > lastResults.length) {
            output.write('nothing to show\n');
            break;
          }

          output.write(`${lastResults[index - 1].text}\n`);
          break;
        }
        case 'meet': {
          const title = command.argText || 'untitled';
          session = new SessionContext(title);
          recoveryPath = createRecoveryFile(session);
          output.write(`Meeting: ${title}\n`);
          break;
        }
        case 'help':
          printHelp(output, options.availableCommands);
          break;
        case 'status':
          output.write(
            `Notebook: ${ConfigService.instance.config.activeNotebook}\n`,
          );
          break;
        case 'quit':
          exiting = true;
          rl.close();
          break;
        case 'search':
        case 'query':
          await forwardCommand(
            output,
            options.runCli,
            options.availableCommands,
            command.name,
            command.args,
          );
          break;
        default:
          output.write('unknown command \u00b7 /help\n');
          break;
      }

      if (!exiting) {
        refreshPrompt();
      }
    }
  } finally {
    persistHistory(rl);
  }
}
/* eslint-enable no-restricted-syntax, no-continue */
