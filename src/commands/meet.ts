import { Args, Command } from '@oclif/core';
import { startSession } from '../core/session';

export default class Meet extends Command {
  static description = 'manage meeting notes';

  static args = {
    subcommand: Args.string({ required: true }),
    title: Args.string({ required: false }),
  } as const;

  async run(): Promise<void> {
    const { args } = await this.parse(Meet);

    if (args.subcommand === 'start') {
      const title = args.title ?? 'untitled';
      try {
        await startSession(title);
      } catch (err) {
        this.error((err as Error).message);
      }
    } else {
      this.error(`Unknown subcommand: ${args.subcommand}`);
    }
  }
}
