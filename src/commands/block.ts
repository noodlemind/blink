import { Command } from '@oclif/core';
import { captureBlockInput, blockCapture } from '../core/block';

export default class Block extends Command {
  static description = 'capture a multi-line note block';

  // eslint-disable-next-line class-methods-use-this
  async run(): Promise<void> {
    const body = await captureBlockInput();
    await blockCapture(body);
  }
}
