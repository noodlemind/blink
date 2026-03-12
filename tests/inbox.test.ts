import * as fs from 'fs';
import * as path from 'path';
import * as os from 'os';
import {
  inboxAppend,
  inboxAppendRaw,
  registerPostWriteHook,
  clearPostWriteHooks,
  type NoteRef,
  type CaptureContext,
} from '../src/core/inbox';

describe('inboxAppend', () => {
  let tempDir: string;
  let originalBlinkHome: string | undefined;

  beforeEach(() => {
    tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-test-'));
    const notebookDir = path.join(tempDir, 'notebooks', 'active');
    fs.mkdirSync(notebookDir, { recursive: true });

    originalBlinkHome = process.env.BLINK_HOME;
    process.env.BLINK_HOME = tempDir;

    // Reset singletons
    const PathService = require('../src/core/paths').default;
    (PathService as any).instanceRef = undefined;
    const ConfigService = require('../src/core/config').default;
    (ConfigService as any).instanceRef = undefined;

    clearPostWriteHooks();
  });

  afterEach(() => {
    if (fs.existsSync(tempDir)) {
      fs.rmSync(tempDir, { recursive: true, force: true });
    }

    if (originalBlinkHome === undefined) {
      delete process.env.BLINK_HOME;
    } else {
      process.env.BLINK_HOME = originalBlinkHome;
    }

    const PathService = require('../src/core/paths').default;
    (PathService as any).instanceRef = undefined;
    const ConfigService = require('../src/core/config').default;
    (ConfigService as any).instanceRef = undefined;
  });

  it('appends text to daily file and returns NoteRef with lineStart and lineEnd', async () => {
    const noteRef: NoteRef = await inboxAppend('Test note content');

    expect(noteRef).toBeDefined();
    expect(noteRef.id).toBeDefined();
    expect(noteRef.timestamp).toBeDefined();
    expect(noteRef.filepath).toBeDefined();
    expect(noteRef.lineStart).toBeGreaterThanOrEqual(1);
    expect(noteRef.lineEnd).toBeGreaterThanOrEqual(noteRef.lineStart);

    const content = fs.readFileSync(noteRef.filepath, 'utf8');
    expect(content).toContain('Test note content');
    expect(content).toContain('<!-- blink:entry -->');
  });

  it('increments lineStart for multiple notes', async () => {
    const first = await inboxAppend('First note');
    const second = await inboxAppend('Second note');

    expect(second.lineStart).toBeGreaterThan(first.lineStart);
    expect(first.filepath).toBe(second.filepath);

    const content = fs.readFileSync(first.filepath, 'utf8');
    expect(content).toContain('First note');
    expect(content).toContain('Second note');
  });

  it('accepts optional context parameter', async () => {
    const context: CaptureContext = {
      cwd: '/some/path',
      git: 'main',
      window: 'Terminal',
    };

    const noteRef = await inboxAppend('Note with context', context);
    expect(noteRef).toBeDefined();
    expect(noteRef.id).toBeDefined();
  });

  it('generates unique IDs for different notes', async () => {
    const note1 = await inboxAppend('Note 1');
    const note2 = await inboxAppend('Note 2');
    expect(note1.id).not.toBe(note2.id);
  });

  it('includes proper timestamp format', async () => {
    const noteRef = await inboxAppend('Timestamp test');
    expect(noteRef.timestamp).toMatch(/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/);
  });

  it('adds entry delimiter before each note', async () => {
    await inboxAppend('First');
    await inboxAppend('Second');

    const noteRef = await inboxAppend('Third');
    const content = fs.readFileSync(noteRef.filepath, 'utf8');
    const delimCount = (content.match(/<!-- blink:entry -->/g) || []).length;
    expect(delimCount).toBe(3);
  });

  it('fires post-write hooks after append', async () => {
    const hookCalls: Array<{ noteRef: NoteRef; text: string }> = [];
    registerPostWriteHook((noteRef, text) => {
      hookCalls.push({ noteRef, text });
    });

    await inboxAppend('hook test');

    expect(hookCalls).toHaveLength(1);
    expect(hookCalls[0].text).toContain('hook test');
    expect(hookCalls[0].noteRef.filepath).toBeDefined();
  });

  it('catches and logs post-write hook errors without failing', async () => {
    const errorSpy = jest.spyOn(console, 'error').mockImplementation();

    registerPostWriteHook(() => {
      throw new Error('hook boom');
    });

    const noteRef = await inboxAppend('should not throw');

    expect(noteRef).toBeDefined();
    expect(errorSpy).toHaveBeenCalledWith(
      'Post-write hook failed:',
      'hook boom',
    );

    errorSpy.mockRestore();
  });

  it('ignores duplicate post-write hook registrations', async () => {
    const hook = jest.fn();
    registerPostWriteHook(hook);
    registerPostWriteHook(hook);

    await inboxAppend('duplicate hook test');

    expect(hook).toHaveBeenCalledTimes(1);
  });

  it('creates a new file path when DailyFileResolver returns a missing file', async () => {
    const missingFile = path.join(tempDir, 'notebooks', 'active', 'missing.md');
    const DailyFileResolver = require('../src/core/daily').default;
    const todaySpy = jest.spyOn(DailyFileResolver, 'today').mockReturnValue(missingFile);

    const noteRef = await inboxAppend('fresh file note');

    expect(noteRef.lineStart).toBe(1);
    expect(noteRef.lineEnd).toBe(2);
    expect(fs.existsSync(missingFile)).toBe(true);

    todaySpy.mockRestore();
  });

  it('logs non-Error hook failures as strings', async () => {
    const errorSpy = jest.spyOn(console, 'error').mockImplementation();

    registerPostWriteHook(() => {
      throw 'hook string';
    });

    await inboxAppend('string failure');

    expect(errorSpy).toHaveBeenCalledWith(
      'Post-write hook failed:',
      'hook string',
    );

    errorSpy.mockRestore();
  });
});

describe('inboxAppendRaw', () => {
  let tempDir: string;
  let originalBlinkHome: string | undefined;

  beforeEach(() => {
    tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-test-'));
    const notebookDir = path.join(tempDir, 'notebooks', 'active');
    fs.mkdirSync(notebookDir, { recursive: true });

    originalBlinkHome = process.env.BLINK_HOME;
    process.env.BLINK_HOME = tempDir;

    const PathService = require('../src/core/paths').default;
    (PathService as any).instanceRef = undefined;
    const ConfigService = require('../src/core/config').default;
    (ConfigService as any).instanceRef = undefined;

    clearPostWriteHooks();
  });

  afterEach(() => {
    if (fs.existsSync(tempDir)) {
      fs.rmSync(tempDir, { recursive: true, force: true });
    }

    if (originalBlinkHome === undefined) {
      delete process.env.BLINK_HOME;
    } else {
      process.env.BLINK_HOME = originalBlinkHome;
    }

    const PathService = require('../src/core/paths').default;
    (PathService as any).instanceRef = undefined;
    const ConfigService = require('../src/core/config').default;
    (ConfigService as any).instanceRef = undefined;
  });

  it('appends raw text without timestamp prefix', async () => {
    const noteRef = await inboxAppendRaw('### Session Title\nline 1\nline 2');

    const content = fs.readFileSync(noteRef.filepath, 'utf8');
    expect(content).toContain('### Session Title');
    expect(content).not.toMatch(/\d{2}:\d{2} ### Session Title/);
  });

  it('computes correct lineEnd for multi-line content', async () => {
    const noteRef = await inboxAppendRaw('line 1\nline 2\nline 3');

    expect(noteRef.lineEnd).toBeGreaterThan(noteRef.lineStart);
  });

  it('fires post-write hooks', async () => {
    const hookCalls: Array<{ text: string }> = [];
    registerPostWriteHook((_noteRef, text) => {
      hookCalls.push({ text });
    });

    await inboxAppendRaw('raw hook test');

    expect(hookCalls).toHaveLength(1);
    expect(hookCalls[0].text).toBe('raw hook test');
  });

  it('creates a new raw note when DailyFileResolver returns a missing file', async () => {
    const missingFile = path.join(tempDir, 'notebooks', 'active', 'raw-missing.md');
    const DailyFileResolver = require('../src/core/daily').default;
    const todaySpy = jest.spyOn(DailyFileResolver, 'today').mockReturnValue(missingFile);

    const noteRef = await inboxAppendRaw('raw fresh file');

    expect(noteRef.lineStart).toBe(1);
    expect(noteRef.lineEnd).toBe(2);
    expect(fs.existsSync(missingFile)).toBe(true);

    todaySpy.mockRestore();
  });
});
