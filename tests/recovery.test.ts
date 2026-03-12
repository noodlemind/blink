import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { SessionContext } from '../src/core/session';
import { createRecoveryFile, updateRecoveryFile, removeRecoveryFile } from '../src/core/recovery';
import PathService from '../src/core/paths';
import ConfigService from '../src/core/config';

describe('recovery helpers', () => {
  let tmpDir: string;

  beforeEach(() => {
    tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-rec-'));
    process.env.BLINK_HOME = tmpDir;
    delete (PathService as any).instanceRef;
    delete (ConfigService as any).instanceRef;
  });

  afterEach(() => {
    fs.rmSync(tmpDir, { recursive: true, force: true });
    delete process.env.BLINK_HOME;
  });

  it('creates, updates, and removes recovery file', () => {
    const ctx = new SessionContext('Test');
    const file = createRecoveryFile(ctx);
    expect(fs.existsSync(file)).toBe(true);
    let state = JSON.parse(fs.readFileSync(file, 'utf8'));
    expect(state.buffer).toEqual([]);

    ctx.addLine('one');
    updateRecoveryFile(file, ctx);
    state = JSON.parse(fs.readFileSync(file, 'utf8'));
    expect(state.buffer).toEqual(['one']);

    removeRecoveryFile(file);
    expect(fs.existsSync(file)).toBe(false);
  });

  it('reuses the recovery directory when it already exists', () => {
    fs.mkdirSync(PathService.instance.recoveryDir, { recursive: true });

    const file = createRecoveryFile(new SessionContext('Existing'));

    expect(fs.existsSync(file)).toBe(true);
  });

  it('ignores missing recovery files when removing', () => {
    const missingFile = path.join(tmpDir, 'state', 'recovery', 'missing.buf');

    expect(() => removeRecoveryFile(missingFile)).not.toThrow();
  });
});
