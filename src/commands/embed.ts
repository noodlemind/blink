import { Command, Flags } from '@oclif/core';
import SqliteStore from '../core/store';
import { getProvider, initProvider, CopilotProvider } from '../core/copilot';
import ConfigService from '../core/config';

const BATCH_SIZE = 10;

export default class Embed extends Command {
  static description = 'generate embeddings for un-embedded notes using Copilot';

  static flags = {
    force: Flags.boolean({
      char: 'f',
      description: 're-embed all notes, not just un-embedded ones',
      default: false,
    }),
    'batch-size': Flags.integer({
      description: 'number of notes to embed per API call',
      default: BATCH_SIZE,
    }),
  };

  // eslint-disable-next-line class-methods-use-this
  async run(): Promise<void> {
    const { flags } = await this.parse(Embed);
    const batchSize = flags['batch-size'];

    const config = ConfigService.instance.load();
    if (config.provider !== 'copilot') {
      console.log('Copilot provider not configured. Set provider to "copilot" in config.json.');
      return;
    }

    initProvider(config);
    const copilot = getProvider();
    if (!copilot) {
      console.log('Failed to initialize Copilot provider.');
      return;
    }

    if (!copilot.isAuthenticated()) {
      await Embed.authenticate(copilot);
    }

    const store = SqliteStore.instance;
    const docIds = flags.force
      ? store.getAllActiveDocIds()
      : store.getUnembeddedDocIds();

    if (docIds.length === 0) {
      console.log('All notes are already embedded.');
      return;
    }

    console.log(`Embedding ${docIds.length} notes...`);

    let embedded = 0;
    let failed = 0;

    for (let i = 0; i < docIds.length; i += batchSize) {
      const batch = docIds.slice(i, i + batchSize);
      const docs = batch
        .map((id) => store.getDocById(id))
        .filter((d): d is NonNullable<typeof d> => d !== undefined);

      const texts = docs.map((d) => `${d.title}\n${d.body}`.slice(0, 8000));

      try {
        // eslint-disable-next-line no-await-in-loop
        const embeddings = await copilot.embed(texts);

        docs.forEach((doc, j) => {
          store.insertEmbedding(doc.id, embeddings[j]);
        });

        embedded += docs.length;
        process.stdout.write(`\r  ${embedded}/${docIds.length} embedded`);
      } catch (err) {
        failed += batch.length;
        console.error(
          `\nBatch failed: ${err instanceof Error ? err.message : String(err)}`,
        );

        if (err instanceof Error && err.message.includes('429')) {
          const backoff = Math.min(2 ** Math.floor(i / batchSize) * 1000, 30000);
          const jitter = Math.random() * 1000;
          // eslint-disable-next-line no-await-in-loop
          await new Promise((resolve) => { setTimeout(resolve, backoff + jitter); });
        }
      }
    }

    console.log(`\n\u2713 embedded ${embedded} notes${failed > 0 ? `, ${failed} failed` : ''}`);
  }

  private static async authenticate(copilot: CopilotProvider): Promise<void> {
    console.log('Starting Copilot authentication...');
    console.log('This will send your note content to GitHub Copilot servers for AI processing.');

    const deviceCode = await copilot.startDeviceFlow();
    console.log(`\nOpen: ${deviceCode.verification_uri}`);
    console.log(`Enter code: ${deviceCode.user_code}\n`);
    console.log('Waiting for authorization...');

    await copilot.pollForToken(deviceCode.device_code, deviceCode.interval);
    console.log('\u2713 authenticated with Copilot\n');
  }
}
