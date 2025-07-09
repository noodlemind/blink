import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import * as readline from 'node:readline';
import { SessionContext, saveSession } from './session';

export interface RecoveryState {
  title: string;
  start: string;
  buffer: string[];
}

function recoveryDir(): string {
  const home = process.env.BLINK_HOME ?? path.join(os.homedir(), 'blink');
  return path.join(home, 'recovery');
}

export function createRecoveryFile(ctx: SessionContext): string {
  const dir = recoveryDir();
  if (!fs.existsSync(dir)) {
    fs.mkdirSync(dir, { recursive: true });
  }
  const file = path.join(dir, `${Date.now()}.buf`);
  const state: RecoveryState = {
    title: ctx.title,
    start: ctx.start.toISOString(),
    buffer: ctx.buffer,
  };
  fs.writeFileSync(file, JSON.stringify(state, null, 2));
  return file;
}

export function updateRecoveryFile(file: string, ctx: SessionContext): void {
  const state: RecoveryState = {
    title: ctx.title,
    start: ctx.start.toISOString(),
    buffer: ctx.buffer,
  };
  fs.writeFileSync(file, JSON.stringify(state, null, 2));
}

export function removeRecoveryFile(file: string): void {
  if (file && fs.existsSync(file)) {
    fs.unlinkSync(file);
  }
}

async function defaultPrompt(question: string): Promise<boolean> {
  const rl = readline.createInterface({ input: process.stdin, output: process.stdout });
  return new Promise((resolve) => {
    rl.question(question, (answer) => {
      rl.close();
      resolve(/^y(es)?$/i.test(answer.trim()));
    });
  });
}

export async function checkRecovery(promptFn = defaultPrompt): Promise<void> {
  const dir = recoveryDir();
  if (!fs.existsSync(dir)) return;
  const files = fs.readdirSync(dir).filter((f) => f.endsWith('.buf'));

  const tasks = files.map(async (f) => {
    const full = path.join(dir, f);
    let state: RecoveryState | undefined;
    try {
      state = JSON.parse(fs.readFileSync(full, 'utf8')) as RecoveryState;
    } catch {
      state = undefined;
    }
    if (!state) {
      fs.unlinkSync(full);
      return;
    }

    const yes = await promptFn(`Recover session "${state.title}" from ${f}? (y/N) `);
    if (yes) {
      const ctx = new SessionContext(state.title);
      ctx.start = new Date(state.start);
      ctx.buffer = state.buffer;
      ctx.end = new Date();
      await saveSession(ctx);
      console.log(`Recovered session "${state.title}"`);
    }
    fs.unlinkSync(full);
  });

  await Promise.all(tasks);
}
