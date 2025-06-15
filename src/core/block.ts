import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { spawnSync } from 'child_process';
import { quickCapture } from './quick';

export async function captureBlockInput(
  stdin: NodeJS.ReadStream = process.stdin,
): Promise<string> {
  const { isTTY } = stdin as { isTTY?: boolean };
  if (isTTY) {
    const editor =
      process.env.EDITOR || (process.platform === 'win32' ? 'notepad' : 'nano');
    const tmpFile = path.join(os.tmpdir(), `blink-${Date.now()}.txt`);
    fs.writeFileSync(tmpFile, '');
    spawnSync(editor, [tmpFile], { stdio: 'inherit' });
    const text = fs.readFileSync(tmpFile, 'utf8');
    fs.unlinkSync(tmpFile);
    return text;
  }

  return new Promise<string>((resolve) => {
    let data = '';
    stdin.setEncoding('utf8');
    stdin.on('data', (chunk) => {
      data += chunk;
    });
    stdin.on('end', () => {
      resolve(data);
    });
  });
}

export async function blockCapture(body: string): Promise<void> {
  const lines = body.replace(/\r\n/g, '\n').split('\n');
  // eslint-disable-next-line no-restricted-syntax
  for (const line of lines) {
    if (line.trim()) {
      // eslint-disable-next-line no-await-in-loop
      await quickCapture(line);
    }
  }
}
