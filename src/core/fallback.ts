import * as os from 'os';
import * as path from 'path';
import { ClassicLevel } from 'classic-level';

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

  private db: ClassicLevel<string, QuickCapture>;

  private constructor() {
    const home = process.env.BLINK_HOME ?? path.join(os.homedir(), 'blink');
    const dbPath = path.join(home, 'inbox.db');
    this.db = new ClassicLevel<string, QuickCapture>(dbPath, { valueEncoding: 'json' });
  }

  public static get instance(): FallbackQueue {
    if (!FallbackQueue.instanceRef) {
      FallbackQueue.instanceRef = new FallbackQueue();
    }
    return FallbackQueue.instanceRef;
  }

  public async enqueue(entry: QuickCapture): Promise<void> {
    if (!entry.text?.trim()) {
      throw new Error('Note text cannot be empty');
    }
    const key = `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`;
    await this.db.put(key, entry);
  }

  public async flush(
    processor: (entry: QuickCapture) => Promise<unknown>,
  ): Promise<number> {
    let count = 0;
    const iterator = this.db.iterator({ keys: true, values: true });
    const entries: Array<[string, QuickCapture]> = [];
    
    // Collect all entries first
    // eslint-disable-next-line no-restricted-syntax
    for await (const [key, value] of iterator) {
      entries.push([key, value]);
    }
    
    // Process and delete entries sequentially
    await entries.reduce(async (promise, [key, value]) => {
      await promise;
      await processor(value);
      await this.db.del(key);
      count += 1;
    }, Promise.resolve());
    return count;
  }

  public async close(): Promise<void> {
    await this.db.close();
  }
}

export default FallbackQueue;
