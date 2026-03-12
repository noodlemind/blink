import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { init } from '../src/core/init';
import { clearPostWriteHooks, inboxAppend } from '../src/core/inbox';
import PathService from '../src/core/paths';
import ConfigService from '../src/core/config';
import SqliteStore from '../src/core/store';

describe('init integration', () => {
  let tmpDir: string;

  const runInit = async (): Promise<void> => {
    await init();
  };

  beforeEach(() => {
    tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-test-'));
    process.env.BLINK_HOME = tmpDir;
    delete (PathService as any).instanceRef;
    delete (ConfigService as any).instanceRef;
    (SqliteStore as any).instanceRef = undefined;
    clearPostWriteHooks();
  });

  afterEach(() => {
    fs.rmSync(tmpDir, { recursive: true, force: true });
    delete process.env.BLINK_HOME;
    (SqliteStore as any).instanceRef = undefined;
    clearPostWriteHooks();
    jest.restoreAllMocks();
  });

  it('creates directories quietly', async () => {
    await runInit();
    expect(fs.existsSync(path.join(tmpDir, 'notebooks', 'active'))).toBe(true);
    expect(fs.existsSync(path.join(tmpDir, 'templates'))).toBe(true);
    expect(fs.existsSync(path.join(tmpDir, 'state'))).toBe(true);
    expect(fs.existsSync(path.join(tmpDir, 'state', 'recovery'))).toBe(true);

    await runInit();
  });

  it('uses home directory when BLINK_HOME is not set', async () => {
    delete process.env.BLINK_HOME;
    const homeDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-home-'));
    const blinkDir = path.join(homeDir, 'blink');
    const originalHome = process.env.HOME;
    process.env.HOME = homeDir;
    delete (PathService as any).instanceRef;

    try {
      await runInit();
      expect(fs.existsSync(path.join(blinkDir, 'notebooks', 'active'))).toBe(true);
      expect(fs.existsSync(path.join(blinkDir, 'templates'))).toBe(true);
      expect(fs.existsSync(path.join(blinkDir, 'state', 'recovery'))).toBe(true);
    } finally {
      if (originalHome === undefined) {
        delete process.env.HOME;
      } else {
        process.env.HOME = originalHome;
      }
      fs.rmSync(homeDir, { recursive: true, force: true });
    }
  });

  it('logs Error indexing failures without breaking capture', async () => {
    await runInit();
    jest.spyOn(SqliteStore, 'instance', 'get').mockImplementation(() => {
      throw new Error('db boom');
    });
    const errorSpy = jest.spyOn(console, 'error').mockImplementation();

    await inboxAppend('note still saved');

    expect(errorSpy).toHaveBeenCalledWith(
      'Index write failed (note saved to file):',
      'db boom',
    );
  });

  it('logs non-Error indexing failures without breaking capture', async () => {
    await runInit();
    jest.spyOn(SqliteStore, 'instance', 'get').mockImplementation(() => {
      throw 'db string';
    });
    const errorSpy = jest.spyOn(console, 'error').mockImplementation();

    await inboxAppend('note still saved');

    expect(errorSpy).toHaveBeenCalledWith(
      'Index write failed (note saved to file):',
      'db string',
    );
  });
});
