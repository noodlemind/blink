import * as fs from 'fs';
import { type SpawnSyncReturns } from 'child_process';
import { Readable } from 'stream';
import Block from '../../src/commands/block';
import * as block from '../../src/core/block';
import { captureBlockInput } from '../../src/core/block';

const originalPlatform = process.platform;

describe('captureBlockInput (command tests)', () => {
  afterEach(() => {
    jest.restoreAllMocks();
    delete process.env.EDITOR;
    Object.defineProperty(process, 'platform', { value: originalPlatform });
  });

  it('reads piped multiline input unchanged', async () => {
    const input = 'line one\nline two\n';
    const stream = Readable.from([input]) as unknown as NodeJS.ReadStream;
    Object.defineProperty(stream, 'isTTY', { value: false });

    const result = await captureBlockInput(stream);
    expect(result).toBe(input);
  });

  it('invokes editor when stdin is TTY', async () => {
    Object.defineProperty(process.stdin, 'isTTY', { value: true });
    Object.defineProperty(process, 'platform', { value: 'linux' });

    const calls: Array<{ cmd: string; args?: readonly string[] }> = [];
    const runner = ((cmd: string, args?: readonly string[]) => {
      calls.push({ cmd, args });
      if (args && args[0]) {
        fs.writeFileSync(args[0], 'hello\nworld\n');
      }
      return { status: 0 } as SpawnSyncReturns<Buffer>;
    }) as typeof import('child_process').spawnSync;

    const result = await captureBlockInput(process.stdin, runner);
    const file = calls[0].args?.[0] as string;
    expect(calls).toHaveLength(1);
    expect(calls[0]).toEqual({ cmd: 'nano', args: [file] });
    expect(result).toBe('hello\nworld\n');
  });

  it('throws when editor spawn fails', async () => {
    Object.defineProperty(process.stdin, 'isTTY', { value: true });
    const runner = (() => ({ error: new Error('fail') })) as unknown as typeof import('child_process').spawnSync;

    await expect(captureBlockInput(process.stdin, runner)).rejects.toThrow(
      'Editor spawn failed: fail',
    );
  });

  it('rejects when piped stream errors', async () => {
    const stream = new Readable({
      read() {
        this.emit('error', new Error('bad pipe'));
      },
    }) as unknown as NodeJS.ReadStream;
    Object.defineProperty(stream, 'isTTY', { value: false });

    await expect(captureBlockInput(stream)).rejects.toThrow('bad pipe');
  });

  it('runs the block command end-to-end', async () => {
    jest.spyOn(block, 'captureBlockInput').mockResolvedValueOnce('hello');
    const blockSpy = jest.spyOn(block, 'blockCapture').mockResolvedValueOnce({} as any);

    await Block.run([]);

    expect(blockSpy).toHaveBeenCalledWith('hello');
  });
});
