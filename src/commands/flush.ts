import { Command } from '@oclif/core';
import FallbackQueue from '../core/fallback';
import { inboxAppend } from '../core/inbox';

export default class Flush extends Command {
  static description = 'flush queued notes to today\'s file';

  // eslint-disable-next-line class-methods-use-this
  async run(): Promise<void> {
    const count = await FallbackQueue.instance.flush(async (entry) => {
      await inboxAppend(entry.text, entry.context);
    });
    console.log(`\u2713 flushed ${count} notes`);
  }
}
