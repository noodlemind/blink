import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { Readable } from 'stream';
import { captureBlockInput, blockCapture } from '../src/core/block';

describe('captureBlockInput', () => {
  afterEach(() => {
    jest.restoreAllMocks();
    delete process.env.EDITOR;
  });

  it('reads from stdin when not a TTY', async () => {
    const input = 'one\ntwo\n';
    const stream = Readable.from([input]) as unknown as NodeJS.ReadStream;
    Object.defineProperty(stream, 'isTTY', { value: false });

    const result = await captureBlockInput(stream);
    expect(result).toBe(input);
  });
});

import PathService from '../src/core/paths';
import ConfigService from '../src/core/config';
import { clearPostWriteHooks } from '../src/core/inbox';

describe('blockCapture', () => {
  let tmpDir: string;

  beforeEach(() => {
    tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-block-'));
    process.env.BLINK_HOME = tmpDir;
    delete (PathService as any).instanceRef;
    delete (ConfigService as any).instanceRef;
    clearPostWriteHooks();
  });

  afterEach(() => {
    fs.rmSync(tmpDir, { recursive: true, force: true });
    delete process.env.BLINK_HOME;
    delete (PathService as any).instanceRef;
    delete (ConfigService as any).instanceRef;
    jest.useRealTimers();
  });

  it('appends note with delimiter and tags are in body text', async () => {
    const fakeNow = new Date('2025-06-07T15:04:00Z');
    jest.useFakeTimers().setSystemTime(fakeNow);

    await blockCapture('line with [[Foo]] and #bar');

    const file = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    const content = fs.readFileSync(file, 'utf8');

    expect(content).toContain('<!-- blink:entry -->');
    expect(content).toContain('line with [[Foo]] and #bar');
  });

  it('skips empty input', async () => {
    await blockCapture('');
    await blockCapture('   ');

    const dir = path.join(tmpDir, 'notebooks', 'active');
    // No daily file created for empty input
    const files = fs.existsSync(dir) ? fs.readdirSync(dir).filter(f => f.endsWith('.md')) : [];
    expect(files).toHaveLength(0);
  });

  it('normalizes CRLF to LF', async () => {
    await blockCapture('line1\r\nline2\r\n');

    const dir = path.join(tmpDir, 'notebooks', 'active');
    const files = fs.readdirSync(dir).filter(f => f.endsWith('.md'));
    const content = fs.readFileSync(path.join(dir, files[0]), 'utf8');

    expect(content).not.toContain('\r');
    expect(content).toContain('line1\nline2');
  });
});
