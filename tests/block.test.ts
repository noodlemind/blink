import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import * as child_process from 'child_process';
import { Readable } from 'stream';
import { captureBlockInput } from '../src/core/block';

const originalPlatform = process.platform;

describe('captureBlockInput', () => {
  afterEach(() => {
    jest.restoreAllMocks();
    delete process.env.EDITOR;
    Object.defineProperty(process, 'platform', { value: originalPlatform });
  });

  it('reads from stdin when not a TTY', async () => {
    const input = 'one\ntwo\n';
    const stream = Readable.from([input]) as unknown as NodeJS.ReadStream;
    Object.defineProperty(stream, 'isTTY', { value: false });

    const result = await captureBlockInput(stream);
    expect(result).toBe(input);
  });

  it('spawns default editor when TTY on unix', async () => {
    Object.defineProperty(process.stdin, 'isTTY', { value: true });
    Object.defineProperty(process, 'platform', { value: 'linux' });

    const spawnSpy = jest
      .spyOn(child_process, 'spawnSync')
      .mockImplementation((cmd: string, args?: readonly string[]) => {
        if (args && args[0]) {
          fs.writeFileSync(args[0], 'hello');
        }
        return {} as any;
      });

    const result = await captureBlockInput();
    const file = spawnSpy.mock.calls[0][1]?.[0] as string;
    expect(spawnSpy).toHaveBeenCalledWith('nano', [file], { stdio: 'inherit' });
    expect(result).toBe('hello');
  });

  it('uses notepad on windows when EDITOR unset', async () => {
    Object.defineProperty(process.stdin, 'isTTY', { value: true });
    Object.defineProperty(process, 'platform', { value: 'win32' });

    const spawnSpy = jest
      .spyOn(child_process, 'spawnSync')
      .mockImplementation((cmd: string, args?: readonly string[]) => {
        if (args && args[0]) {
          fs.writeFileSync(args[0], 'win');
        }
        return {} as any;
      });

    const result = await captureBlockInput();
    const file = spawnSpy.mock.calls[0][1]?.[0] as string;
    expect(spawnSpy).toHaveBeenCalledWith('notepad', [file], { stdio: 'inherit' });
    expect(result).toBe('win');
  });

  it('throws when editor spawn fails', async () => {
    Object.defineProperty(process.stdin, 'isTTY', { value: true });
    jest.spyOn(child_process, 'spawnSync').mockReturnValue({ error: new Error('fail') } as any);
    await expect(captureBlockInput()).rejects.toThrow('fail');
  });
});

import PathService from '../src/core/paths';
import ConfigService from '../src/core/config';
import JsonIndex from '../src/core/index';
import { blockCapture } from '../src/core/block';

describe('blockCapture', () => {
  let tmpDir: string;

  beforeEach(() => {
    tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-block-'));
    process.env.BLINK_HOME = tmpDir;
    delete (PathService as any).instanceRef;
    delete (ConfigService as any).instanceRef;
    delete (JsonIndex as any).instanceRef;
  });

  afterEach(() => {
    fs.rmSync(tmpDir, { recursive: true, force: true });
    delete process.env.BLINK_HOME;
  });

  it('appends note and updates indices', async () => {
    const fakeNow = new Date('2025-06-07T15:04:00Z');
    jest.useFakeTimers().setSystemTime(fakeNow);

    await blockCapture('line with [[Foo]] and #bar');
    jest.runAllTicks();

    const file = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    const lines = fs.readFileSync(file, 'utf8').trimEnd().split('\n');

    const expectedTime = fakeNow.toLocaleTimeString('en-US', {
      hour: '2-digit',
      minute: '2-digit',
      hour12: false,
    });

    expect(lines[0]).toBe('# 2025-06-07');
    expect(lines[1]).toBe(`${expectedTime} line with [[Foo]] and #bar`);

    const active = path.join(tmpDir, 'notebooks', 'active');
    const backlinks = JSON.parse(fs.readFileSync(path.join(active, 'backlinks.json'), 'utf8'));
    const tags = JSON.parse(fs.readFileSync(path.join(active, 'tags.json'), 'utf8'));

    expect(backlinks.Foo).toHaveLength(1);
    expect(tags.bar).toHaveLength(1);

    jest.useRealTimers();
  });
});
