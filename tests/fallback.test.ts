import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { quickCapture } from '../src/core/quick';
import * as inbox from '../src/core/inbox';
import FallbackQueue, { QuickCapture } from '../src/core/fallback';
import PathService from '../src/core/paths';
import ConfigService from '../src/core/config';


describe('FallbackQueue', () => {
  let tmpDir: string;

  beforeEach(() => {
    tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-fb-'));
    process.env.BLINK_HOME = tmpDir;
    delete (PathService as any).instanceRef;
    delete (ConfigService as any).instanceRef;
    delete (FallbackQueue as any).instanceRef;
  });

  afterEach(() => {
    fs.rmSync(tmpDir, { recursive: true, force: true });
    delete process.env.BLINK_HOME;
  });

  it('queues note on failure and flushes to file', async () => {
    const spy = jest
      .spyOn(inbox, 'inboxAppend')
      .mockRejectedValueOnce(new Error('disk full'));

    await quickCapture('queued note');
    expect(spy).toHaveBeenCalled();

    const flushed = await FallbackQueue.instance.flush(async (entry) => {
      await inbox.inboxAppend(entry.text, entry.context);
    });
    expect(flushed).toBe(1);

    const files = fs.readdirSync(
      path.join(tmpDir, 'notebooks', 'active'),
    );
    const file = path.join(tmpDir, 'notebooks', 'active', files[0]);
    const content = fs.readFileSync(file, 'utf8');
    expect(content).toContain('queued note');

    const remaining = await FallbackQueue.instance.flush(async () => {});
    expect(remaining).toBe(0);
  });

  it('uses homedir when BLINK_HOME is unset', async () => {
    delete process.env.BLINK_HOME;
    const home = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-home-'));
    fs.mkdirSync(path.join(home, 'blink'));
    jest.spyOn(os, 'homedir').mockReturnValue(home);
    delete (FallbackQueue as any).instanceRef;

    const entry: QuickCapture = {
      id: '1',
      ts: new Date().toISOString(),
      text: 'hi',
      layer: 'user',
    };
    await FallbackQueue.instance.enqueue(entry);
    const count = await FallbackQueue.instance.flush(async () => {});
    expect(count).toBe(1);
    fs.rmSync(home, { recursive: true, force: true });
    (os.homedir as jest.Mock).mockRestore();
  });
});
