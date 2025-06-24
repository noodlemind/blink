import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { performance } from 'perf_hooks';
import { quickCapture } from '../src/core/quick';
import PathService from '../src/core/paths';
import ConfigService from '../src/core/config';

describe('performance - quick capture latency', () => {
  let tmpDir: string;

  beforeEach(() => {
    tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-perf-'));
    process.env.BLINK_HOME = tmpDir;
    delete (PathService as any).instanceRef;
    delete (ConfigService as any).instanceRef;
  });

  afterEach(() => {
    fs.rmSync(tmpDir, { recursive: true, force: true });
    delete process.env.BLINK_HOME;
  });

  it('P95 latency under 200ms for 100 captures', async () => {
    const durations: number[] = [];

    // suppress console.log noise
    const spy = jest.spyOn(console, 'log').mockImplementation();

    // warm up to avoid first-run overhead
    for (let i = 0; i < 5; i += 1) {
      await quickCapture(`warm ${i}`);
    }

    for (let i = 0; i < 100; i += 1) {
      const start = performance.now();
      await quickCapture(`note ${i}`);
      durations.push(performance.now() - start);
    }

    spy.mockRestore();

    durations.sort((a, b) => a - b);
    const index = Math.floor(durations.length * 0.95) - 1;
    const p95 = durations[Math.max(0, index)];

    // allow some headroom for slower CI environments
    expect(p95).toBeLessThan(200);
  });
});
