import * as readline from 'node:readline';
import { inboxAppendRaw } from './inbox';
import {
  createRecoveryFile,
  updateRecoveryFile,
  removeRecoveryFile,
} from './recovery';

export class SessionContext {
  title: string;

  start: Date;

  end?: Date;

  buffer: string[];

  cancelled = false;

  constructor(title: string) {
    this.title = title;
    this.start = new Date();
    this.buffer = [];
  }

  addLine(line: string): void {
    this.buffer.push(line);
  }
}

function isValidTag(tag: string): boolean {
  return /^[A-Za-z0-9_-]+$/.test(tag);
}

function parseWikiLink(text: string): string | null {
  const match = text.match(/^\[\[([^\]]+)\]\]$/);
  return match ? match[1] : null;
}

function processCommand(
  ctx: SessionContext,
  iface: readline.Interface,
  output: NodeJS.WriteStream,
  cmd: string,
  rest: string,
  original: string,
): void {
  switch (cmd) {
    case '/end':
      iface.close();
      break;
    case '/cancel':
      ctx.cancelled = true;
      ctx.buffer = [];
      iface.close();
      break;
    case '/todo':
      if (rest) {
        ctx.addLine(`- [ ] ${rest}`);
      } else if (ctx.buffer.length > 0) {
        ctx.buffer[ctx.buffer.length - 1] =
          `- [ ] ${ctx.buffer[ctx.buffer.length - 1]}`;
      }
      break;
    case '/tag':
      if (ctx.buffer.length > 0 && rest && isValidTag(rest)) {
        ctx.buffer[ctx.buffer.length - 1] += ` #${rest}`;
      }
      break;
    case '/link':
      if (ctx.buffer.length > 0) {
        const target = parseWikiLink(rest);
        if (target) {
          ctx.buffer[ctx.buffer.length - 1] += ` [[${target}]]`;
        }
      }
      break;
    case '/help':
      output.write(
        'Available commands: /end /cancel /todo [/text] /tag <name> ' +
          '/link [[target]] /help\n',
      );
      break;
    default:
      ctx.addLine(original);
  }
}

export async function saveSession(ctx: SessionContext): Promise<string> {
  const startStr = ctx.start.toLocaleTimeString('en-US', {
    hour: '2-digit',
    minute: '2-digit',
    hour12: false,
  });
  const end = ctx.end ?? new Date();
  const endStr = end.toLocaleTimeString('en-US', {
    hour: '2-digit',
    minute: '2-digit',
    hour12: false,
  });
  const header = `### 📝 ${ctx.title} (${startStr}-${endStr})`;
  const body = ctx.buffer.join('\n');
  const note = await inboxAppendRaw(`${header}\n${body}`);
  return note.filepath;
}

export async function startSession(
  title: string,
  input: NodeJS.ReadStream = process.stdin,
  output: NodeJS.WriteStream = process.stdout,
): Promise<SessionContext> {
  const sanitized = title.trim();
  if (!sanitized) {
    throw new Error('title cannot be empty');
  }

  const ctx = new SessionContext(sanitized);
  const iface = readline.createInterface({ input, output, terminal: true });
  const recoveryPath = createRecoveryFile(ctx);

  const restoreRaw =
    input.isTTY && typeof input.setRawMode === 'function'
      ? () => input.setRawMode(false)
      : () => {};

  try {
    if (input.isTTY && typeof input.setRawMode === 'function') {
      input.setRawMode(true);
    }

    output.write(
      `Starting session "${sanitized}". Type /help for commands\n`,
    );

    iface.on('line', (line: string) => {
      const trimmed = line.trim();
      if (!trimmed.startsWith('/')) {
        ctx.addLine(line);
      } else {
        const [cmd, ...restParts] = trimmed.split(' ');
        const rest = restParts.join(' ');
        processCommand(ctx, iface, output, cmd, rest, line);
      }
      updateRecoveryFile(recoveryPath, ctx);
    });

    await new Promise<void>((resolve) => {
      iface.on('close', resolve);
    });
  } catch (err) {
    output.write(`Error: ${(err as Error).message}\n`);
    throw err;
  } finally {
    restoreRaw();
  }

  if (!ctx.cancelled) {
    ctx.end = new Date();
    const file = await saveSession(ctx);
    output.write(`\u2713 session saved to ${file}\n`);
  }
  removeRecoveryFile(recoveryPath);
  return ctx;
}
