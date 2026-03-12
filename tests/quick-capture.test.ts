import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { quickCapture } from '../src/core/quick';
import { clearPostWriteHooks } from '../src/core/inbox';
import PathService from '../src/core/paths';
import ConfigService from '../src/core/config';

describe('quickCapture', () => {
  let tmpDir: string;

  beforeEach(() => {
    tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-qc-'));
    process.env.BLINK_HOME = tmpDir;
    delete (PathService as any).instanceRef;
    delete (ConfigService as any).instanceRef;
    clearPostWriteHooks();
  });

  afterEach(() => {
    fs.rmSync(tmpDir, { recursive: true, force: true });
    delete process.env.BLINK_HOME;
    delete (PathService as any).instanceRef;
    delete (ConfigService as any).instanceRef;
    jest.useRealTimers();
  });

  it('appends timestamped line to today\'s file', async () => {
    const fakeNow = new Date('2025-06-07T15:04:00Z');
    jest.useFakeTimers().setSystemTime(fakeNow);

    await quickCapture('hello');

    const file = path.join(tmpDir, 'notebooks', 'active', '2025-06-07.md');
    const content = fs.readFileSync(file, 'utf8');

    expect(content).toContain('<!-- blink:entry -->');
    expect(content).toContain('hello');

    const expectedTime = fakeNow.toLocaleTimeString('en-US', {
      hour: '2-digit',
      minute: '2-digit',
      hour12: false,
    });
    expect(content).toContain(`${expectedTime} hello`);
  });
});
