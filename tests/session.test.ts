import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { Readable, Writable } from 'stream';
import { startSession } from '../src/core/session';
import PathService from '../src/core/paths';
import ConfigService from '../src/core/config';


describe('startSession', () => {
  let tmpDir: string;

  beforeEach(() => {
    tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-session-'));
    process.env.BLINK_HOME = tmpDir;
    delete (PathService as any).instanceRef;
    delete (ConfigService as any).instanceRef;
  });

  afterEach(() => {
    fs.rmSync(tmpDir, { recursive: true, force: true });
    delete process.env.BLINK_HOME;
  });

  it('captures lines and saves to todays file', async () => {
    const now = new Date('2025-06-07T09:00:00Z');
    jest.useFakeTimers().setSystemTime(now);

    const input = Readable.from(['one\n', 'two\n', '/end\n']) as unknown as NodeJS.ReadStream;
    Object.defineProperty(input, 'isTTY', { value: false });

    const output = new Writable({ write(_chunk, _enc, cb) { cb(); } }) as NodeJS.WriteStream;

    const ctx = await startSession('Demo', input, output);

    const file = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    const lines = fs.readFileSync(file, 'utf8').trimEnd().split('\n');

    expect(lines[1]).toMatch(/^### 📝 Demo/);
    expect(lines.slice(2)).toEqual(['one', 'two']);
    expect(ctx.buffer).toEqual(['one', 'two']);

    jest.useRealTimers();
  });
});
