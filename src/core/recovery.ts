import * as fs from 'fs';
import * as path from 'path';
import { SessionContext, saveSession } from './session';
import PathService from './paths';

export interface RecoveryState {
  title: string;
  start: string;
  buffer: string[];
}

function recoveryDirs(): string[] {
  const dirs = [
    PathService.instance.recoveryDir,
    PathService.instance.legacyRecoveryDir,
  ];

  return Array.from(new Set(dirs));
}

export function createRecoveryFile(ctx: SessionContext): string {
  const dir = PathService.instance.recoveryDir;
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
  void question;
  return true;
}

export async function checkRecovery(promptFn = defaultPrompt): Promise<void> {
  const dirs = recoveryDirs().filter((dir) => fs.existsSync(dir));
  if (dirs.length === 0) return;

  for (const dir of dirs) {
    const files = fs.readdirSync(dir).filter((f) => f.endsWith('.buf'));

    for (const fileName of files) {
      const fullPath = path.join(dir, fileName);
      let state: RecoveryState | undefined;

      try {
        state = JSON.parse(fs.readFileSync(fullPath, 'utf8')) as RecoveryState;
      } catch {
        state = undefined;
      }

      if (!state || state.buffer.length === 0) {
        fs.unlinkSync(fullPath);
        continue;
      }

      const shouldRecover = await promptFn('');
      if (shouldRecover) {
        const ctx = new SessionContext(state.title);
        ctx.start = new Date(state.start);
        ctx.buffer = state.buffer;
        ctx.end = new Date();
        await saveSession(ctx);
        console.log(`Recovered session "${state.title}"`);
      }

      fs.unlinkSync(fullPath);
    }
  }
}
