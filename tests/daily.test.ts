import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import DailyFileResolver from '../src/core/daily';
import PathService from '../src/core/paths';
import ConfigService from '../src/core/config';

describe('DailyFileResolver.today', () => {
  let tmpDir: string;

  beforeEach(() => {
    tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-daily-'));
    process.env.BLINK_HOME = tmpDir;
    delete (PathService as any).instanceRef;
    delete (ConfigService as any).instanceRef;
  });

  afterEach(() => {
    fs.rmSync(tmpDir, { recursive: true, force: true });
    delete process.env.BLINK_HOME;
  });

  it('returns file path within active notebook and creates it with header', () => {
    const today = new Date('2025-06-07T00:00:00Z');
    jest.useFakeTimers().setSystemTime(today);

    const file = DailyFileResolver.today();

    const expected = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    expect(file).toBe(expected);
    expect(fs.existsSync(file)).toBe(true);
    const content = fs.readFileSync(file, 'utf8');
    expect(content).toBe('# 2025-06-07\n');

    jest.useRealTimers();
  });
});
