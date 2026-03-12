import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { Readable, Writable } from 'stream';
import { EventEmitter } from 'events';
import * as readline from 'node:readline';
import DailyFileResolver from '../src/core/daily';
import { startSession, saveSession, SessionContext } from '../src/core/session';
import { checkRecovery } from '../src/core/recovery';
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

    expect(lines[1]).toBe('<!-- blink:entry -->');
    expect(lines[2]).toMatch(/^### 📝 Demo/);
    expect(lines.slice(3)).toEqual(['one', 'two']);
    expect(ctx.buffer).toEqual(['one', 'two']);

    (DailyFileResolver.today as jest.Mock).mockRestore();
  });

  it('creates and removes recovery buffer', async () => {
    const input = Readable.from([]) as unknown as NodeJS.ReadStream;
    Object.defineProperty(input, 'isTTY', { value: false });
    const output = new Writable({ write(_c, _e, cb) { cb(); } }) as NodeJS.WriteStream;

    const emitter = new EventEmitter() as any;
    emitter.close = () => emitter.emit('close');
    mockedReadline.createInterface.mockImplementationOnce(() => emitter as any);

    const expectedFile = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    fs.mkdirSync(path.dirname(expectedFile), { recursive: true });
    fs.writeFileSync(expectedFile, '# 2025-06-07\n');
    jest.spyOn(DailyFileResolver, 'today').mockReturnValue(expectedFile);

    const promise = startSession('Recover', input, output);

    emitter.emit('line', 'draft');
    await new Promise((r) => setImmediate(r));
    const recDir = path.join(tmpDir, 'state', 'recovery');
    const files = fs.readdirSync(recDir).filter((f) => f.endsWith('.buf'));
    expect(files).toHaveLength(1);
    const state = JSON.parse(fs.readFileSync(path.join(recDir, files[0]), 'utf8'));
    expect(state.buffer).toEqual(['draft']);

    emitter.emit('line', '/end');
    emitter.emit('close');
    const ctx = await promise;

    expect(fs.readdirSync(recDir)).toHaveLength(0);
    expect(ctx.buffer).toEqual(['draft']);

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

  it('applies slash commands to the last note line', async () => {
    const input = Readable.from([]) as NodeJS.ReadStream;
    Object.defineProperty(input, 'isTTY', { value: false });
    const output = new Writable({ write(_c, _e, cb) { cb(); } }) as NodeJS.WriteStream;

    const emitter = new EventEmitter() as any;
    emitter.close = () => emitter.emit('close');
    mockedReadline.createInterface.mockImplementationOnce(() => {
      setImmediate(() => {
        emitter.emit('line', 'work on feature');
        emitter.emit('line', '/todo');
        emitter.emit('line', '/tag urgent');
        emitter.emit('line', '/link [[ISSUE-1]]');
        emitter.emit('line', '/end');
        emitter.emit('close');
      });
      return emitter as any;
    });

    const expectedFile = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    fs.mkdirSync(path.dirname(expectedFile), { recursive: true });
    fs.writeFileSync(expectedFile, '# 2025-06-07\n');
    jest.spyOn(DailyFileResolver, 'today').mockReturnValue(expectedFile);

    const ctx = await startSession('Slash', input, output);

    const lines = fs.readFileSync(expectedFile, 'utf8').trimEnd().split('\n');
    expect(lines[3]).toBe('- [ ] work on feature #urgent [[ISSUE-1]]');
    expect(ctx.buffer).toEqual(['- [ ] work on feature #urgent [[ISSUE-1]]']);

    (DailyFileResolver.today as jest.Mock).mockRestore();
  });

  it('cancels session without saving', async () => {
    const input = Readable.from([]) as NodeJS.ReadStream;
    Object.defineProperty(input, 'isTTY', { value: false });
    const output = new Writable({ write(_c, _e, cb) { cb(); } }) as NodeJS.WriteStream;

    const emitter = new EventEmitter() as any;
    emitter.close = () => emitter.emit('close');
    mockedReadline.createInterface.mockImplementationOnce(() => {
      setImmediate(() => {
        emitter.emit('line', 'draft notes');
        emitter.emit('line', '/cancel');
      });
      return emitter as any;
    });

    const expectedFile = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    fs.mkdirSync(path.dirname(expectedFile), { recursive: true });
    fs.writeFileSync(expectedFile, '# 2025-06-07\n');
    jest.spyOn(DailyFileResolver, 'today').mockReturnValue(expectedFile);

    const ctx = await startSession('Cancelled', input, output);

    const lines = fs.readFileSync(expectedFile, 'utf8').trimEnd().split('\n');
    expect(lines).toEqual(['# 2025-06-07']);
    expect(ctx.buffer).toEqual([]);
    expect(ctx.cancelled).toBe(true);

    (DailyFileResolver.today as jest.Mock).mockRestore();
  });

  it('handles todo command with inline text', async () => {
    const input = Readable.from([]) as NodeJS.ReadStream;
    Object.defineProperty(input, 'isTTY', { value: false });
    const output = new Writable({ write(_c, _e, cb) { cb(); } }) as NodeJS.WriteStream;

    const emitter = new EventEmitter() as any;
    emitter.close = () => emitter.emit('close');
    mockedReadline.createInterface.mockImplementationOnce(() => {
      setImmediate(() => {
        emitter.emit('line', '/todo buy milk');
        emitter.emit('line', '/end');
        emitter.emit('close');
      });
      return emitter as any;
    });

    const expectedFile = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    fs.mkdirSync(path.dirname(expectedFile), { recursive: true });
    fs.writeFileSync(expectedFile, '# 2025-06-07\n');
    jest.spyOn(DailyFileResolver, 'today').mockReturnValue(expectedFile);

    const ctx = await startSession('Todo', input, output);

    const lines = fs.readFileSync(expectedFile, 'utf8').trimEnd().split('\n');
    expect(lines[3]).toBe('- [ ] buy milk');
    expect(ctx.buffer).toEqual(['- [ ] buy milk']);

    (DailyFileResolver.today as jest.Mock).mockRestore();
  });

  it('does not silently capture unknown slash commands', async () => {
    const input = Readable.from([]) as NodeJS.ReadStream;
    Object.defineProperty(input, 'isTTY', { value: false });
    const chunks: Buffer[] = [];
    const output = new Writable({
      write(chunk, _e, cb) {
        chunks.push(Buffer.from(chunk));
        cb();
      },
    }) as NodeJS.WriteStream;

    const emitter = new EventEmitter() as any;
    emitter.close = () => emitter.emit('close');
    mockedReadline.createInterface.mockImplementationOnce(() => {
      setImmediate(() => {
        emitter.emit('line', '/unknown command');
        emitter.emit('line', '/end');
        emitter.emit('close');
      });
      return emitter as any;
    });

    const expectedFile = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    fs.mkdirSync(path.dirname(expectedFile), { recursive: true });
    fs.writeFileSync(expectedFile, '# 2025-06-07\n');
    jest.spyOn(DailyFileResolver, 'today').mockReturnValue(expectedFile);

    const ctx = await startSession('Unknown', input, output);

    const lines = fs.readFileSync(expectedFile, 'utf8').trimEnd().split('\n');
    expect(lines).toHaveLength(3);
    expect(lines[1]).toBe('<!-- blink:entry -->');
    expect(lines[2]).toMatch(/^### 📝 Unknown \(\d{2}:\d{2}-\d{2}:\d{2}\)$/);
    expect(ctx.buffer).toEqual([]);
    expect(Buffer.concat(chunks).toString()).toContain('unknown command');

    (DailyFileResolver.today as jest.Mock).mockRestore();
  });

  it('captures escaped slash lines literally', async () => {
    const input = Readable.from([]) as NodeJS.ReadStream;
    Object.defineProperty(input, 'isTTY', { value: false });
    const output = new Writable({ write(_c, _e, cb) { cb(); } }) as NodeJS.WriteStream;

    const emitter = new EventEmitter() as any;
    emitter.close = () => emitter.emit('close');
    mockedReadline.createInterface.mockImplementationOnce(() => {
      setImmediate(() => {
        emitter.emit('line', '//end');
        emitter.emit('line', '/end');
        emitter.emit('close');
      });
      return emitter as any;
    });

    const expectedFile = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    fs.mkdirSync(path.dirname(expectedFile), { recursive: true });
    fs.writeFileSync(expectedFile, '# 2025-06-07\n');
    jest.spyOn(DailyFileResolver, 'today').mockReturnValue(expectedFile);

    const ctx = await startSession('Escaped', input, output);

    const lines = fs.readFileSync(expectedFile, 'utf8').trimEnd().split('\n');
    expect(lines[3]).toBe('/end');
    expect(ctx.buffer).toEqual(['/end']);

    (DailyFileResolver.today as jest.Mock).mockRestore();
  });

  it('shows help output for /help command', async () => {
    const input = Readable.from([]) as NodeJS.ReadStream;
    Object.defineProperty(input, 'isTTY', { value: false });
    const chunks: Buffer[] = [];
    const output = new Writable({
      write(chunk, _e, cb) {
        chunks.push(Buffer.from(chunk));
        cb();
      },
    }) as NodeJS.WriteStream;

    const emitter = new EventEmitter() as any;
    emitter.close = () => emitter.emit('close');
    mockedReadline.createInterface.mockImplementationOnce(() => {
      setImmediate(() => {
        emitter.emit('line', '/help');
        emitter.emit('line', '/end');
        emitter.emit('close');
      });
      return emitter as any;
    });

    const expectedFile = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    fs.mkdirSync(path.dirname(expectedFile), { recursive: true });
    fs.writeFileSync(expectedFile, '# 2025-06-07\n');
    jest.spyOn(DailyFileResolver, 'today').mockReturnValue(expectedFile);

    await startSession('Help', input, output);

    const text = Buffer.concat(chunks).toString();
    expect(text).toContain('Available commands');

    (DailyFileResolver.today as jest.Mock).mockRestore();
  });

  it('ignores invalid tag names and links', async () => {
    const input = Readable.from([]) as NodeJS.ReadStream;
    Object.defineProperty(input, 'isTTY', { value: false });
    const output = new Writable({ write(_c, _e, cb) { cb(); } }) as NodeJS.WriteStream;

    const emitter = new EventEmitter() as any;
    emitter.close = () => emitter.emit('close');
    mockedReadline.createInterface.mockImplementationOnce(() => {
      setImmediate(() => {
        emitter.emit('line', 'note');
        emitter.emit('line', '/tag bad tag');
        emitter.emit('line', '/link invalid');
        emitter.emit('line', '/link [[good]]');
        emitter.emit('line', '/end');
        emitter.emit('close');
      });
      return emitter as any;
    });

    const expectedFile = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    fs.mkdirSync(path.dirname(expectedFile), { recursive: true });
    fs.writeFileSync(expectedFile, '# 2025-06-07\n');
    jest.spyOn(DailyFileResolver, 'today').mockReturnValue(expectedFile);

    const ctx = await startSession('Validate', input, output);

    const lines = fs.readFileSync(expectedFile, 'utf8').trimEnd().split('\n');
    expect(lines[3]).toBe('note [[good]]');
    expect(ctx.buffer).toEqual(['note [[good]]']);

    (DailyFileResolver.today as jest.Mock).mockRestore();
  });

  it('does not tag when no note line exists', async () => {
    const input = Readable.from([]) as NodeJS.ReadStream;
    Object.defineProperty(input, 'isTTY', { value: false });
    const output = new Writable({ write(_c, _e, cb) { cb(); } }) as NodeJS.WriteStream;

    const emitter = new EventEmitter() as any;
    emitter.close = () => emitter.emit('close');
    mockedReadline.createInterface.mockImplementationOnce(() => {
      setImmediate(() => {
        emitter.emit('line', '/tag todo');
        emitter.emit('line', '/end');
        emitter.emit('close');
      });
      return emitter as any;
    });

    const expectedFile = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    fs.mkdirSync(path.dirname(expectedFile), { recursive: true });
    fs.writeFileSync(expectedFile, '# 2025-06-07\n');
    jest.spyOn(DailyFileResolver, 'today').mockReturnValue(expectedFile);

    const ctx = await startSession('NoTag', input, output);

    const lines = fs.readFileSync(expectedFile, 'utf8').trimEnd().split('\n');
    expect(lines[0]).toBe('# 2025-06-07');
    expect(lines[1]).toBe('<!-- blink:entry -->');
    expect(lines[2]).toMatch(/^### 📝 NoTag/);
    expect(ctx.buffer).toEqual([]);

    (DailyFileResolver.today as jest.Mock).mockRestore();
  });

  it('does not link when no note line exists', async () => {
    const input = Readable.from([]) as NodeJS.ReadStream;
    Object.defineProperty(input, 'isTTY', { value: false });
    const output = new Writable({ write(_c, _e, cb) { cb(); } }) as NodeJS.WriteStream;

    const emitter = new EventEmitter() as any;
    emitter.close = () => emitter.emit('close');
    mockedReadline.createInterface.mockImplementationOnce(() => {
      setImmediate(() => {
        emitter.emit('line', '/link [[X]]');
        emitter.emit('line', '/end');
        emitter.emit('close');
      });
      return emitter as any;
    });

    const expectedFile = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    fs.mkdirSync(path.dirname(expectedFile), { recursive: true });
    fs.writeFileSync(expectedFile, '# 2025-06-07\n');
    jest.spyOn(DailyFileResolver, 'today').mockReturnValue(expectedFile);

    const ctx = await startSession('NoLink', input, output);

    const lines = fs.readFileSync(expectedFile, 'utf8').trimEnd().split('\n');
    expect(lines[0]).toBe('# 2025-06-07');
    expect(lines[1]).toBe('<!-- blink:entry -->');
    expect(lines[2]).toMatch(/^### 📝 NoLink/);
    expect(ctx.buffer).toEqual([]);

    (DailyFileResolver.today as jest.Mock).mockRestore();
  });

  it('toggles raw mode when cancelling a tty session', async () => {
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
        emitter.emit('line', '/cancel');
      });
      return emitter as any;
    });

    await startSession('RawCancel', input, output);

    (DailyFileResolver.today as jest.Mock).mockRestore();

    expect(setRaw.mock.calls).toEqual([[true], [false]]);
  });
});

describe('saveSession', () => {
  let tmpDir: string;

  beforeEach(() => {
    tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-session-save-'));
    process.env.BLINK_HOME = tmpDir;
    delete (PathService as any).instanceRef;
    delete (ConfigService as any).instanceRef;
  });

  afterEach(() => {
    fs.rmSync(tmpDir, { recursive: true, force: true });
    delete process.env.BLINK_HOME;
  });

  it('writes a header using provided end time', async () => {
    const ctx = new SessionContext('Demo');
    ctx.start = new Date('2025-06-07T10:00:00Z');
    ctx.end = new Date('2025-06-07T11:00:00Z');
    ctx.addLine('hello');
    const expectedStart = ctx.start.toLocaleTimeString('en-US', {
      hour: '2-digit',
      minute: '2-digit',
      hour12: false,
    });
    const expectedEnd = ctx.end.toLocaleTimeString('en-US', {
      hour: '2-digit',
      minute: '2-digit',
      hour12: false,
    });

    const expectedFile = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    fs.mkdirSync(path.dirname(expectedFile), { recursive: true });
    fs.writeFileSync(expectedFile, '# 2025-06-07\n');
    jest.spyOn(DailyFileResolver, 'today').mockReturnValue(expectedFile);

    const file = await saveSession(ctx);
    expect(file).toBe(expectedFile);
    const lines = fs.readFileSync(expectedFile, 'utf8').trimEnd().split('\n');
    expect(lines[1]).toBe('<!-- blink:entry -->');
    expect(lines[2]).toBe(`### 📝 Demo (${expectedStart}-${expectedEnd})`);
    expect(lines[3]).toBe('hello');

    (DailyFileResolver.today as jest.Mock).mockRestore();
  });

  it('uses current time when end not set', async () => {
    const ctx = new SessionContext('Demo');
    ctx.start = new Date('2025-06-07T10:00:00Z');
    ctx.addLine('line');
    const expectedStart = ctx.start.toLocaleTimeString('en-US', {
      hour: '2-digit',
      minute: '2-digit',
      hour12: false,
    });

    const expectedFile = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    fs.mkdirSync(path.dirname(expectedFile), { recursive: true });
    fs.writeFileSync(expectedFile, '# 2025-06-07\n');
    jest.spyOn(DailyFileResolver, 'today').mockReturnValue(expectedFile);

    const file = await saveSession(ctx);
    expect(file).toBe(expectedFile);
    const lines = fs.readFileSync(expectedFile, 'utf8').trimEnd().split('\n');
    expect(lines[1]).toBe('<!-- blink:entry -->');
    expect(lines[1]).toMatch(
      /^<!-- blink:entry -->$/,
    );
    expect(lines[2]).toMatch(
      new RegExp(`^### 📝 Demo \\(${expectedStart}-\\d{2}:\\d{2}\\)$`),
    );

    (DailyFileResolver.today as jest.Mock).mockRestore();
  });
});

describe('checkRecovery', () => {
  let tmpDir: string;

  beforeEach(() => {
    tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-recover-'));
    process.env.BLINK_HOME = tmpDir;
    delete (PathService as any).instanceRef;
    delete (ConfigService as any).instanceRef;
  });

  afterEach(() => {
    fs.rmSync(tmpDir, { recursive: true, force: true });
    delete process.env.BLINK_HOME;
  });

  it('restores buffer automatically', async () => {
    const recDir = path.join(tmpDir, 'state', 'recovery');
    fs.mkdirSync(recDir, { recursive: true });
    const state = { title: 'Crash', start: new Date('2025-06-07T10:00:00Z').toISOString(), buffer: ['line'] };
    fs.writeFileSync(path.join(recDir, 'test.buf'), JSON.stringify(state));

    const expectedFile = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    fs.mkdirSync(path.dirname(expectedFile), { recursive: true });
    fs.writeFileSync(expectedFile, '# 2025-06-07\n');
    jest.spyOn(DailyFileResolver, 'today').mockReturnValue(expectedFile);

    await checkRecovery();

    const lines = fs.readFileSync(expectedFile, 'utf8').trimEnd().split('\n');
    expect(lines[3]).toBe('line');
    expect(fs.readdirSync(recDir)).toHaveLength(0);

    (DailyFileResolver.today as jest.Mock).mockRestore();
  });

  it('allows injected recovery policy to skip restore', async () => {
    const recDir = path.join(tmpDir, 'state', 'recovery');
    fs.mkdirSync(recDir, { recursive: true });
    const state = { title: 'Crash', start: new Date().toISOString(), buffer: ['x'] };
    fs.writeFileSync(path.join(recDir, 'test.buf'), JSON.stringify(state));

    const expectedFile = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    fs.mkdirSync(path.dirname(expectedFile), { recursive: true });
    fs.writeFileSync(expectedFile, '# 2025-06-07\n');
    jest.spyOn(DailyFileResolver, 'today').mockReturnValue(expectedFile);

    const prompt = jest.fn().mockResolvedValue(false);
    await checkRecovery(prompt);

    const lines = fs.readFileSync(expectedFile, 'utf8').trimEnd().split('\n');
    expect(lines).toEqual(['# 2025-06-07']);
    expect(fs.readdirSync(recDir)).toHaveLength(0);

    (DailyFileResolver.today as jest.Mock).mockRestore();
  });

  it('ignores invalid recovery files', async () => {
    const recDir = path.join(tmpDir, 'state', 'recovery');
    fs.mkdirSync(recDir, { recursive: true });
    fs.writeFileSync(path.join(recDir, 'bad.buf'), '{ not json');

    await expect(checkRecovery(jest.fn())).resolves.toBeUndefined();
    expect(fs.readdirSync(recDir)).toHaveLength(0);
  });

  it('does nothing when directory missing', async () => {
    await expect(checkRecovery(jest.fn())).resolves.toBeUndefined();
  });

  it('uses the default auto-recovery policy', async () => {
    const recDir = path.join(tmpDir, 'state', 'recovery');
    fs.mkdirSync(recDir, { recursive: true });
    const state = { title: 'Prompt', start: new Date().toISOString(), buffer: ['x'] };
    fs.writeFileSync(path.join(recDir, 'p.buf'), JSON.stringify(state));

    const expectedFile = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    fs.mkdirSync(path.dirname(expectedFile), { recursive: true });
    fs.writeFileSync(expectedFile, '# 2025-06-07\n');
    jest.spyOn(DailyFileResolver, 'today').mockReturnValue(expectedFile);

    await checkRecovery();

    const lines = fs.readFileSync(expectedFile, 'utf8').trimEnd().split('\n');
    expect(lines[3]).toBe('x');

    (DailyFileResolver.today as jest.Mock).mockRestore();
  });

  it('recovers legacy recovery buffers and skips empty ones', async () => {
    const legacyDir = path.join(tmpDir, 'recovery');
    fs.mkdirSync(legacyDir, { recursive: true });
    fs.writeFileSync(
      path.join(legacyDir, 'legacy.buf'),
      JSON.stringify({
        title: 'Legacy',
        start: new Date().toISOString(),
        buffer: ['legacy line'],
      }),
    );
    fs.writeFileSync(
      path.join(legacyDir, 'empty.buf'),
      JSON.stringify({
        title: 'Empty',
        start: new Date().toISOString(),
        buffer: [],
      }),
    );

    const expectedFile = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    fs.mkdirSync(path.dirname(expectedFile), { recursive: true });
    fs.writeFileSync(expectedFile, '# 2025-06-07\n');
    jest.spyOn(DailyFileResolver, 'today').mockReturnValue(expectedFile);

    await checkRecovery();

    const lines = fs.readFileSync(expectedFile, 'utf8').trimEnd().split('\n');
    expect(lines).toContain('legacy line');
    expect(fs.readdirSync(legacyDir)).toHaveLength(0);

    (DailyFileResolver.today as jest.Mock).mockRestore();
  });

  it('reads legacy buffers from the legacy recovery directory', async () => {
    const legacyDir = path.join(tmpDir, 'recovery');
    fs.mkdirSync(legacyDir, { recursive: true });
    fs.writeFileSync(
      path.join(legacyDir, 'legacy.buf'),
      JSON.stringify({
        title: 'Legacy',
        start: new Date().toISOString(),
        buffer: ['legacy line'],
      }),
    );

    const expectedFile = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    fs.mkdirSync(path.dirname(expectedFile), { recursive: true });
    fs.writeFileSync(expectedFile, '# 2025-06-07\n');
    jest.spyOn(DailyFileResolver, 'today').mockReturnValue(expectedFile);

    await checkRecovery();

    const lines = fs.readFileSync(expectedFile, 'utf8').trimEnd().split('\n');
    expect(lines).toContain('legacy line');
    expect(fs.readdirSync(legacyDir)).toHaveLength(0);

    (DailyFileResolver.today as jest.Mock).mockRestore();
  });
});
