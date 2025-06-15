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
    jest.spyOn(os, 'tmpdir').mockReturnValue('/tmp');
    jest.spyOn(Date, 'now').mockReturnValue(123);

    const file = path.join('/tmp', 'blink-123.txt');
    const spawnSpy = jest
      .spyOn(child_process, 'spawnSync')
      .mockImplementation(() => {
        fs.writeFileSync(file, 'hello');
        return {} as any;
      });

    const result = await captureBlockInput();
    expect(spawnSpy).toHaveBeenCalledWith('nano', [file], { stdio: 'inherit' });
    expect(result).toBe('hello');
  });

  it('uses notepad on windows when EDITOR unset', async () => {
    Object.defineProperty(process.stdin, 'isTTY', { value: true });
    Object.defineProperty(process, 'platform', { value: 'win32' });
    jest.spyOn(os, 'tmpdir').mockReturnValue('/tmp');
    jest.spyOn(Date, 'now').mockReturnValue(42);

    const file = path.join('/tmp', 'blink-42.txt');
    const spawnSpy = jest
      .spyOn(child_process, 'spawnSync')
      .mockImplementation(() => {
        fs.writeFileSync(file, 'win');
        return {} as any;
      });

    const result = await captureBlockInput();
    expect(spawnSpy).toHaveBeenCalledWith('notepad', [file], {
      stdio: 'inherit',
    });
    expect(result).toBe('win');
  });
});

describe('blockCapture', () => {
  it('splits lines and forwards to quickCapture', async () => {
    const quick = require('../src/core/quick');
    const spy = jest.spyOn(quick, 'quickCapture').mockResolvedValue(undefined);
    await require('../src/core/block').blockCapture('a\nb');
    expect(spy).toHaveBeenCalledTimes(2);
  });
});
