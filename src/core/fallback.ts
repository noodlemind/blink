import * as os from 'os';
import * as path from 'path';
import level = require('level-rocksdb');

export interface QuickCapture {
  id: string;
  ts: string;
  text: string;
  context?: {
    cwd?: string;
    git?: string;
    window?: string;
  };
  layer: 'session' | 'project' | 'user';
}

export class FallbackQueue {
  private static instanceRef: FallbackQueue;
  private db: ReturnType<typeof level>;

  private constructor() {
    const home = process.env.BLINK_HOME ?? path.join(os.homedir(), 'blink');
    const dbPath = path.join(home, 'inbox.db');
    this.db = level(dbPath, { valueEncoding: 'json' });
  }

  public static get instance(): FallbackQueue {
    if (!FallbackQueue.instanceRef) {
      FallbackQueue.instanceRef = new FallbackQueue();
    }
    return FallbackQueue.instanceRef;
  }

  public async enqueue(entry: QuickCapture): Promise<void> {
    const key = `${Date.now()}-${Math.random()}`;
    await this.db.put(key, entry);
  }

  public async flush(
    processor: (entry: QuickCapture) => Promise<unknown>,
  ): Promise<number> {
    let count = 0;
    for await (const [key, value] of this.db.iterator({ keys: true, values: true })) {
      await processor(value as QuickCapture);
      await this.db.del(key);
      count += 1;
    }
    return count;
  }
}

export default FallbackQueue;
