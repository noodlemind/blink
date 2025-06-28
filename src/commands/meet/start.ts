import { Command } from '@oclif/core';
import * as readline from 'node:readline';
import SessionContext from '../../core/session';

export default class MeetStart extends Command {
  static description = 'start a meeting session';

  static args = [{ name: 'title', required: true }];

  async run(): Promise<void> {
    const { args } = await this.parse(MeetStart);
    const ctx = new SessionContext(args.title);

    const rl = readline.createInterface({
      input: process.stdin,
      output: process.stdout,
      terminal: true,
    });

    if (process.stdin.isTTY && typeof process.stdin.setRawMode === 'function') {
      process.stdin.setRawMode(true);
    }

    rl.on('line', (line) => {
      const res = ctx.handleLine(line);
      if (res === 'end' || res === 'cancel') {
        rl.close();
      }
    });

    await new Promise<void>((resolve) => {
      rl.once('close', resolve);
    });

    if (process.stdin.isTTY && typeof process.stdin.setRawMode === 'function') {
      process.stdin.setRawMode(false);
    }
  }
}
