import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { Readable, Writable } from 'stream';
import { EventEmitter } from 'events';
import * as readline from 'node:readline';
import DailyFileResolver from '../src/core/daily';
import { startSession } from '../src/core/session';
import PathService from '../src/core/paths';
import ConfigService from '../src/core/config';


jest.mock('node:readline');

const mockedReadline = readline as jest.Mocked<typeof readline>;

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
    const input = Readable.from([]) as unknown as NodeJS.ReadStream;
    Object.defineProperty(input, 'isTTY', { value: false });

    const output = new Writable({ write(_chunk, _enc, cb) { cb(); } }) as NodeJS.WriteStream;

    const emitter = new EventEmitter() as any;
    emitter.close = () => emitter.emit('close');
    mockedReadline.createInterface.mockImplementationOnce(() => {
      setImmediate(() => {
        emitter.emit('line', 'one');
        emitter.emit('line', 'two');
        emitter.emit('line', '/end');
        emitter.emit('close');
      });
      return emitter as any;
    });

    const expectedFile = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    fs.mkdirSync(path.dirname(expectedFile), { recursive: true });
    fs.writeFileSync(expectedFile, '# 2025-06-07\n');
    jest.spyOn(DailyFileResolver, 'today').mockReturnValue(expectedFile);

    const ctx = await startSession('Demo', input, output);

    const file = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    const lines = fs.readFileSync(file, 'utf8').trimEnd().split('\n');

    expect(lines[1]).toMatch(/^### 📝 Demo/);
    expect(lines.slice(2)).toEqual(['one', 'two']);
    expect(ctx.buffer).toEqual(['one', 'two']);

    (DailyFileResolver.today as jest.Mock).mockRestore();
  });

  it('throws when title is empty', async () => {
    const input = Readable.from([]) as NodeJS.ReadStream;
    Object.defineProperty(input, 'isTTY', { value: false });
    const output = new Writable({ write(_c, _e, cb) { cb(); } }) as NodeJS.WriteStream;
    await expect(startSession('  ', input, output)).rejects.toThrow('title cannot be empty');
  });

  it('toggles raw mode for tty streams', async () => {
    const input = Readable.from([]) as NodeJS.ReadStream;
    Object.defineProperty(input, 'isTTY', { value: true });
    const setRaw = jest.fn();
    Object.defineProperty(input, 'setRawMode', { value: setRaw });
    const output = new Writable({ write(_c, _e, cb) { cb(); } }) as NodeJS.WriteStream;

    const expectedFile = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    fs.mkdirSync(path.dirname(expectedFile), { recursive: true });
    fs.writeFileSync(expectedFile, '# 2025-06-07\n');
    jest.spyOn(DailyFileResolver, 'today').mockReturnValue(expectedFile);

    const emitter = new EventEmitter() as any;
    emitter.close = () => emitter.emit('close');
    mockedReadline.createInterface.mockImplementationOnce(() => {
      setImmediate(() => {
        emitter.emit('line', '/end');
        emitter.emit('close');
      });
      return emitter as any;
    });

    await startSession('TTY', input, output);

    (DailyFileResolver.today as jest.Mock).mockRestore();

    expect(setRaw.mock.calls).toEqual([[true], [false]]);
  });

  it('rethrows errors from readline and prints message', async () => {
    const input = Readable.from([]) as NodeJS.ReadStream;
    Object.defineProperty(input, 'isTTY', { value: true });
    const setRaw = jest.fn();
    Object.defineProperty(input, 'setRawMode', { value: setRaw });
    const chunks: Buffer[] = [];
    const output = new Writable({
      write(chunk, _e, cb) {
        chunks.push(Buffer.from(chunk));
        cb();
      },
    }) as NodeJS.WriteStream;

    const expectedFile = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    fs.mkdirSync(path.dirname(expectedFile), { recursive: true });
    fs.writeFileSync(expectedFile, '# 2025-06-07\n');
    jest.spyOn(DailyFileResolver, 'today').mockReturnValue(expectedFile);

    mockedReadline.createInterface.mockReturnValueOnce(new EventEmitter() as any);
    setRaw.mockImplementationOnce(() => {
      throw new Error('boom');
    });

    await expect(startSession('Err', input, output)).rejects.toThrow('boom');
    const text = Buffer.concat(chunks).toString();
    expect(text).toContain('Error: boom');
    expect(setRaw.mock.calls).toEqual([[true], [false]]);
    (DailyFileResolver.today as jest.Mock).mockRestore();
  });
});
