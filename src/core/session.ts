import * as fs from 'fs';
import * as readline from 'node:readline';
import DailyFileResolver from './daily';

export class SessionContext {
  title: string;

  start: Date;

  end?: Date;

  buffer: string[];

  constructor(title: string) {
    this.title = title;
    this.start = new Date();
    this.buffer = [];
  }

  addLine(line: string): void {
    this.buffer.push(line);
  }
}

export function saveSession(ctx: SessionContext): string {
  const file = DailyFileResolver.today();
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
  fs.appendFileSync(file, `${header}\n${body}\n\n`);
  return file;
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

  const restoreRaw =
    input.isTTY && typeof input.setRawMode === 'function'
      ? () => input.setRawMode(false)
      : () => {};

  try {
    if (input.isTTY && typeof input.setRawMode === 'function') {
      input.setRawMode(true);
    }

    output.write(`Starting session "${sanitized}". Type /end to finish\n`);

    iface.on('line', (line: string) => {
      if (line.trim() === '/end') {
        iface.close();
        return;
      }
      ctx.addLine(line);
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

  ctx.end = new Date();
  const file = saveSession(ctx);
  output.write(`\u2713 session saved to ${file}\n`);
  return ctx;
}
