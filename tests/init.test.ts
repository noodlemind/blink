import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { init } from '../src/core/init';
import PathService from '../src/core/paths';
import ConfigService from '../src/core/config';

describe('init integration', () => {
  let tmpDir: string;

  const runInit = async (): Promise<string> => {
    const spy = jest.spyOn(console, 'log').mockImplementation(() => {});
    await init();
    const output = spy.mock.calls.map(c => c.join(' ')).join('');
    spy.mockRestore();
    return output;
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

  it('creates directories and prints banner only on first run', async () => {
    let out = await runInit();
    expect(out).toMatch(/Welcome to Blink!/);
    expect(fs.existsSync(path.join(tmpDir, 'notebooks', 'active'))).toBe(true);
    expect(fs.existsSync(path.join(tmpDir, 'templates'))).toBe(true);
    expect(fs.existsSync(path.join(tmpDir, 'recovery'))).toBe(true);

    out = await runInit();
    expect(out).not.toMatch(/Welcome to Blink!/);
  });

  it('uses home directory when BLINK_HOME is not set', async () => {
    delete process.env.BLINK_HOME;
    const homeDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-home-'));
    const blinkDir = path.join(homeDir, 'blink');
    
    jest.spyOn(os, 'homedir').mockReturnValue(homeDir);
    delete (PathService as any).instanceRef;
    
    try {
      await runInit();
      expect(fs.existsSync(path.join(blinkDir, 'notebooks', 'active'))).toBe(true);
      expect(fs.existsSync(path.join(blinkDir, 'templates'))).toBe(true);
      expect(fs.existsSync(path.join(blinkDir, 'recovery'))).toBe(true);
    } finally {
      fs.rmSync(homeDir, { recursive: true, force: true });
      (os.homedir as jest.Mock).mockRestore();
    }
  });
});
