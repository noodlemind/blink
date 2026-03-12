import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { spawnSync } from 'child_process';
import { inboxAppend } from './inbox';

export async function captureBlockInput(
  stdin: NodeJS.ReadStream = process.stdin,
): Promise<string> {
  const { isTTY } = stdin as { isTTY?: boolean };
  if (isTTY) {
    const editor =
      process.env.EDITOR || (process.platform === 'win32' ? 'notepad' : 'nano');
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-'));
    const tmpFile = path.join(dir, 'note.txt');
    fs.writeFileSync(tmpFile, '', { mode: 0o600 });

    const result = spawnSync(editor, [tmpFile], { stdio: 'inherit' });

    let text = '';
    try {
      if (result.error) {
        throw new Error(`Editor spawn failed: ${result.error.message}`);
      }
      text = fs.readFileSync(tmpFile, 'utf8');
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
    return text;
  }

  return new Promise<string>((resolve, reject) => {
    let data = '';
    stdin.setEncoding('utf8');
    stdin.on('data', (chunk) => {
      data += chunk;
    });
    stdin.on('end', () => {
      resolve(data);
    });
    stdin.on('error', (err) => {
      reject(err);
    });
  });
}

export async function blockCapture(body: string): Promise<void> {
  const normalized = body.replace(/\r\n/g, '\n').trim();
  if (!normalized) return;

  await inboxAppend(normalized);
  // Tags and backlinks are now searchable via FTS5 body text.
  // No need for separate JsonIndex calls.
}
