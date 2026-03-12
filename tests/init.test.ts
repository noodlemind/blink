import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { init } from '../src/core/init';
import PathService from '../src/core/paths';
import ConfigService from '../src/core/config';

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
  });

  afterEach(() => {
    fs.rmSync(tmpDir, { recursive: true, force: true });
    delete process.env.BLINK_HOME;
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
});
