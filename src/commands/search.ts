import { Args, Command, Flags } from '@oclif/core';
import { searchNotes, searchNotesAsync, type SearchResult, type SearchMode } from '../core/search';

export default class Search extends Command {
  static description = 'search notes using BM25 full-text search or vector similarity';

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
    mode: Flags.string({
      char: 'm',
      description: 'search mode',
      options: ['bm25', 'vector', 'hybrid'],
      default: 'bm25',
    }),
  };

  static strict = false;

  async run(): Promise<void> {
    const { args, flags, argv } = await this.parse(Search);
    const query = (argv as string[]).join(' ') || args.query;
    const mode = flags.mode as SearchMode;

    let results: SearchResult[];

    if (mode === 'vector' || mode === 'hybrid') {
      results = await searchNotesAsync(query, {
        limit: flags.limit,
        from: flags.from,
        to: flags.to,
        mode,
      });
    } else {
      results = searchNotes(query, {
        limit: flags.limit,
        from: flags.from,
        to: flags.to,
      });
    }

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
