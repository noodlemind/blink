import { Command } from '@oclif/core';
import { quickCapture } from '../core/quick.ts';

export default class Quick extends Command {
  static description = 'capture a quick note';

  static strict = false;

  async run(): Promise<void> {
    const noteBody = this.argv.join(' ');
    await quickCapture(noteBody);
  }
}
