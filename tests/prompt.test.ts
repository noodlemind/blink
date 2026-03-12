import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { Readable, Writable } from 'stream';
import * as readline from 'node:readline';
import * as block from '../src/core/block';
import * as quick from '../src/core/quick';
import { parseDailyEntries, startCapturePrompt } from '../src/core/prompt';
import PathService from '../src/core/paths';
import ConfigService from '../src/core/config';

jest.mock('node:readline');

const mockedReadline = readline as jest.Mocked<typeof readline>;

class FakeInterface {
  public history: string[] = [];

  public closed = false;

  public setPrompt = jest.fn();

  public prompt = jest.fn();

  public pause = jest.fn();

  public resume = jest.fn();

  private index = 0;

  constructor(private readonly lines: string[]) {}

  close = (): void => {
    this.closed = true;
  };

  [Symbol.asyncIterator](): AsyncIterator<string> {
    return {
      next: async (): Promise<IteratorResult<string>> => {
        if (this.closed || this.index >= this.lines.length) {
          return { done: true, value: undefined };
        }

        const value = this.lines[this.index];
        this.index += 1;
        this.history.unshift(value);
        return { done: false, value };
      },
    };
  }
}

describe('prompt helpers', () => {
  it('parses timestamped notes and sessions into prompt entries', () => {
    const content = [
      '# 2025-06-07',
      '09:15 quick thought',
      '09:20 first line',
      'second line',
      '### 📝 Weekly sync (10:00-10:30)',
      'agenda item',
    ].join('\n');

    expect(parseDailyEntries(content)).toEqual([
      {
        preview: 'quick thought',
        text: '09:15 quick thought',
        time: '09:15',
      },
      {
        preview: 'first line',
        text: '09:20 first line\nsecond line',
        time: '09:20',
      },
      {
        preview: 'Weekly sync',
        text: '### 📝 Weekly sync (10:00-10:30)\nagenda item',
        time: '10:00',
      },
    ]);
  });

  it('drops empty placeholder entries while parsing', () => {
    const content = ['# 2025-06-07', '', 'orphan line', ''].join('\n');

    expect(parseDailyEntries(content)).toEqual([
      {
        preview: 'orphan line',
        text: 'orphan line',
      },
    ]);
  });

  it('keeps timestamp-like body lines inside multiline entries', () => {
    const content = [
      '# 2025-06-07',
      '09:20 kickoff',
      'details first',
      '09:30 agenda item',
      'more detail',
      '### 📝 Weekly sync (10:00-10:30)',
      '10:15 discuss blockers',
      'wrap up',
      '11:00 standalone note',
    ].join('\n');

    expect(parseDailyEntries(content)).toEqual([
      {
        preview: 'kickoff',
        text: '09:20 kickoff\ndetails first\n09:30 agenda item\nmore detail',
        time: '09:20',
      },
      {
        preview: 'Weekly sync',
        text: '### 📝 Weekly sync (10:00-10:30)\n10:15 discuss blockers\nwrap up',
        time: '10:00',
      },
      {
        preview: 'standalone note',
        text: '11:00 standalone note',
        time: '11:00',
      },
    ]);
  });

  it('keeps timestamp-like body lines inside plain entries', () => {
    const content = [
      '# 2025-06-07',
      'plain intro',
      '09:30 still plain body',
    ].join('\n');

    expect(parseDailyEntries(content)).toEqual([
      {
        preview: 'plain intro',
        text: 'plain intro\n09:30 still plain body',
      },
    ]);
  });

  it('keeps backward-timed body lines inside multiline notes', () => {
    const content = [
      '# 2025-06-07',
      '10:00 current note',
      'details',
      '09:45 earlier body line',
    ].join('\n');

    expect(parseDailyEntries(content)).toEqual([
      {
        preview: 'current note',
        text: '10:00 current note\ndetails\n09:45 earlier body line',
        time: '10:00',
      },
    ]);
  });
});

describe('startCapturePrompt', () => {
  let tmpDir: string;

  const createInput = (): NodeJS.ReadStream => {
    const input = Readable.from([]) as NodeJS.ReadStream;
    Object.defineProperty(input, 'isTTY', { value: true });
    return input;
  };

  const createOutput = (chunks: Buffer[]): NodeJS.WriteStream =>
    new Writable({
      write(chunk, _enc, callback) {
        chunks.push(Buffer.from(chunk));
        callback();
      },
    }) as NodeJS.WriteStream;

  const runPrompt = async (
    lines: string[],
    options: Partial<Parameters<typeof startCapturePrompt>[0]> = {},
  ): Promise<string> => {
    const chunks: Buffer[] = [];
    mockedReadline.createInterface.mockReturnValueOnce(
      new FakeInterface(lines) as unknown as readline.Interface,
    );

    await startCapturePrompt({
      availableCommands: options.availableCommands ?? new Set(),
      input: options.input ?? createInput(),
      output: options.output ?? createOutput(chunks),
      runCli: options.runCli,
    });

    return Buffer.concat(chunks).toString();
  };

  beforeEach(() => {
    tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-prompt-'));
    process.env.BLINK_HOME = tmpDir;
    delete (PathService as any).instanceRef;
    delete (ConfigService as any).instanceRef;
    jest.clearAllMocks();
  });

  afterEach(() => {
    fs.rmSync(tmpDir, { recursive: true, force: true });
    delete process.env.BLINK_HOME;
  });

  it('captures plain text and escaped slash text, then persists prompt state', async () => {
    const output = await runPrompt(['hello world', '//end', '/quit']);

    const file = path.join(tmpDir, 'notebooks', 'active', `${new Date().toISOString().slice(0, 10)}.md`);
    const text = fs.readFileSync(file, 'utf8');
    expect(text).toContain('hello world');
    expect(text).toContain('/end');
    expect(output).toContain('Type to capture');
    expect(output).toContain('✔ captured');
    expect(fs.existsSync(path.join(tmpDir, 'state', 'prompt-seen'))).toBe(true);
    expect(fs.readFileSync(path.join(tmpDir, 'state', 'history'), 'utf8')).toContain('hello world');
  });

  it('supports inline meeting capture and autosave cleanup', async () => {
    const output = await runPrompt([
      '/meet Weekly sync',
      'ship repl',
      '/todo',
      '/tag urgent',
      '/end',
      '/quit',
    ]);

    const file = path.join(tmpDir, 'notebooks', 'active', `${new Date().toISOString().slice(0, 10)}.md`);
    const text = fs.readFileSync(file, 'utf8');
    expect(text).toContain('### 📝 Weekly sync');
    expect(text).toContain('- [ ] ship repl #urgent');
    expect(output).toContain('Meeting: Weekly sync');
    expect(output).toContain('✔ captured · 1 tag · session');
    expect(fs.readdirSync(path.join(tmpDir, 'state', 'recovery'))).toHaveLength(0);
  });

  it('lists todays entries and expands the requested result', async () => {
    const date = new Date().toISOString().slice(0, 10);
    const file = path.join(tmpDir, 'notebooks', 'active', `${date}.md`);
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(
      file,
      [
        `# ${date}`,
        '09:15 quick thought',
        '09:20 first line',
        'second line',
      ].join('\n'),
    );

    const output = await runPrompt(['/today', '/show 2', '/quit']);

    expect(output).toContain('1. 09:15 quick thought');
    expect(output).toContain('2. 09:20 first line');
    expect(output).toContain('09:20 first line\nsecond line');
  });

  it('forwards /query when the command exists', async () => {
    const runCli = jest.fn().mockResolvedValue(undefined);
    const output = await runPrompt(['/query migration strategy', '/quit'], {
      availableCommands: new Set(['query']),
      runCli,
    });

    expect(runCli).toHaveBeenCalledWith(['query', 'migration', 'strategy']);
    expect(output).not.toContain('not available in this build');
  });

  it('prints status and unknown-command guidance tersely', async () => {
    const output = await runPrompt(['/status', '/unknown', '/quit']);

    expect(output).toContain('Notebook: active');
    expect(output).toContain('unknown command · /help');
  });

  it('shows retrieval commands in help when they are available', async () => {
    const output = await runPrompt(['/help', '/quit'], {
      availableCommands: new Set(['search', 'query']),
    });

    expect(output).toContain('/search <query> · /query <query>');
  });

  it('reuses prompt state without repeating the first-run hint and shows fallback help', async () => {
    fs.mkdirSync(path.join(tmpDir, 'state'), { recursive: true });
    fs.writeFileSync(path.join(tmpDir, 'state', 'prompt-seen'), 'seen\n');
    fs.writeFileSync(path.join(tmpDir, 'state', 'history'), 'earlier note\n');

    const output = await runPrompt(['/help', '/quit']);

    expect(output).not.toContain('Type to capture');
    expect(output).toContain('/search and /query become available when those commands exist');
  });

  it('handles blank input, empty today output, and invalid show indices', async () => {
    const output = await runPrompt(['   ', '/today', '/show 2', '/quit']);

    expect(output).toContain('no captures yet');
    expect(output).toContain('nothing to show');
  });

  it('supports inline session help and cancel flows', async () => {
    const output = await runPrompt(['/meet Demo', '/help', '/cancel', '/quit']);

    expect(output).toContain('Available commands: /end /cancel /todo');
    expect(output).toContain('cancelled');
    expect(fs.readdirSync(path.join(tmpDir, 'state', 'recovery'))).toHaveLength(0);
  });

  it('supports the /block flow and queued quick captures', async () => {
    jest.spyOn(block, 'captureBlockInput').mockResolvedValueOnce('body #tag');
    jest.spyOn(block, 'blockCapture').mockResolvedValueOnce({} as any);
    jest.spyOn(quick, 'captureQuickEntry').mockResolvedValueOnce({ status: 'queued' });

    const output = await runPrompt(['/block', 'queued item', '/quit']);

    expect(block.captureBlockInput).toHaveBeenCalled();
    expect(block.blockCapture).toHaveBeenCalledWith('body #tag');
    expect(output).toContain('✔ captured · 1 tag');
    expect(output).toContain('✔ queued');
  });

  it('shows truncation guidance for /today and supports queued escaped-slash captures', async () => {
    const date = new Date().toISOString().slice(0, 10);
    const file = path.join(tmpDir, 'notebooks', 'active', `${date}.md`);
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(
      file,
      [
        `# ${date}`,
        ...Array.from({ length: 11 }, (_value, index) => `09:${index.toString().padStart(2, '0')} note ${index}`),
      ].join('\n'),
    );

    jest.spyOn(quick, 'captureQuickEntry').mockResolvedValueOnce({ status: 'queued' });

    const output = await runPrompt(['/today', '//queued slash', '/quit']);

    expect(output).toContain('10 of 11 shown · /today all');
    expect(output).toContain('✔ queued');
  });

  it('reports link metadata for plain captures', async () => {
    const output = await runPrompt(['[[doc]]', '/quit']);
    expect(output).toContain('✔ captured · 1 link');
  });

  it('reports unavailable retrieval commands', async () => {
    const output = await runPrompt(['/search release notes', '/quit']);

    expect(output).toContain('search not available in this build');
  });
});
