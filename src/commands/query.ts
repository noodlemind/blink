import { Args, Command, Flags } from '@oclif/core';
import { hybridSearch } from '../core/hybrid';
import type { SearchResult } from '../core/search';

export default class Query extends Command {
  static description = 'search notes using hybrid BM25 + vector retrieval with RRF fusion';

  static args = {
    query: Args.string({ description: 'search query', required: true }),
  };

  static flags = {
    limit: Flags.integer({
      char: 'l',
      description: 'maximum number of results',
      default: 10,
    }),
    verbose: Flags.boolean({
      char: 'v',
      description: 'show full note details',
      default: false,
    }),
    json: Flags.boolean({
      description: 'output as JSON',
      default: false,
    }),
    from: Flags.string({
      description: 'filter results from date (YYYY-MM-DD)',
    }),
    to: Flags.string({
      description: 'filter results to date (YYYY-MM-DD)',
    }),
  };

  static strict = false;

  // eslint-disable-next-line class-methods-use-this
  async run(): Promise<void> {
    const { args, flags, argv } = await this.parse(Query);
    const query = (argv as string[]).join(' ') || args.query;

    const results = await hybridSearch(query, {
      limit: flags.limit,
      from: flags.from,
      to: flags.to,
    });

    if (results.length === 0) {
      console.log('No results found.');
      return;
    }

    if (flags.json) {
      console.log(JSON.stringify(results, null, 2));
      return;
    }

    if (flags.verbose) {
      results.forEach((r) => {
        console.log(`[${r.createdAt.slice(0, 16).replace('T', ' ')}] ${r.title}`);
        console.log(`  ${r.file}:${r.lineStart}-${r.lineEnd}`);
        const preview = r.body.split('\n')[0].slice(0, 80);
        if (preview !== r.title) {
          console.log(`  ${preview}`);
        }
        console.log();
      });
      return;
    }

    results.forEach((r) => {
      const preview = r.body.split('\n')[0].slice(0, 80);
      console.log(`${r.file}:${r.lineStart}  ${preview}`);
    });
  }

  static formatCompact(results: SearchResult[]): string {
    return results
      .map((r) => {
        const preview = r.body.split('\n')[0].slice(0, 80);
        return `${r.file}:${r.lineStart}  ${preview}`;
      })
      .join('\n');
  }
}
