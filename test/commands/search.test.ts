import Search from '../../src/commands/search';
import * as searchCore from '../../src/core/search';

describe('Search command', () => {
  afterEach(() => {
    jest.restoreAllMocks();
  });

  it('prints a friendly message when there are no results', async () => {
    const cmd = new Search([], {} as any);
    (cmd as any).parse = jest.fn().mockResolvedValue({
      args: { query: 'kubernetes' },
      argv: ['kubernetes'],
      flags: { limit: 10, verbose: false, json: false, from: undefined, to: undefined, mode: 'bm25' },
    } as any);
    jest.spyOn(searchCore, 'searchNotes').mockReturnValue([]);
    const logSpy = jest.spyOn(console, 'log').mockImplementation();

    await cmd.run();

    expect(searchCore.searchNotes).toHaveBeenCalledWith('kubernetes', {
      limit: 10,
      from: undefined,
      to: undefined,
    });
    expect(logSpy).toHaveBeenCalledWith('No results found.');
  });

  it('prints JSON results for bm25 mode', async () => {
    const results = [{
      file: '2026-03-12.md',
      lineStart: 3,
      lineEnd: 4,
      title: 'Kubernetes note',
      body: 'Kubernetes note',
      score: 1,
      createdAt: '2026-03-12T10:00:00.000Z',
    }];
    const cmd = new Search([], {} as any);
    (cmd as any).parse = jest.fn().mockResolvedValue({
      args: { query: 'kubernetes' },
      argv: ['kubernetes'],
      flags: { limit: 5, verbose: false, json: true, from: '2026-03-01', to: '2026-03-31', mode: 'bm25' },
    } as any);
    jest.spyOn(searchCore, 'searchNotes').mockReturnValue(results as any);
    const logSpy = jest.spyOn(console, 'log').mockImplementation();

    await cmd.run();

    expect(logSpy).toHaveBeenCalledWith(JSON.stringify(results, null, 2));
  });

  it('uses async search for vector mode and prints verbose output', async () => {
    const results = [{
      file: '2026-03-12.md',
      lineStart: 3,
      lineEnd: 4,
      title: 'Kubernetes note',
      body: 'Kubernetes note\nwith more detail',
      score: 1,
      createdAt: '2026-03-12T10:00:00.000Z',
    }];
    const cmd = new Search([], {} as any);
    (cmd as any).parse = jest.fn().mockResolvedValue({
      args: { query: 'semantic search' },
      argv: ['semantic', 'search'],
      flags: { limit: 3, verbose: true, json: false, from: undefined, to: undefined, mode: 'vector' },
    } as any);
    jest.spyOn(searchCore, 'searchNotesAsync').mockResolvedValue(results as any);
    const logSpy = jest.spyOn(console, 'log').mockImplementation();

    await cmd.run();

    expect(searchCore.searchNotesAsync).toHaveBeenCalledWith('semantic search', {
      limit: 3,
      from: undefined,
      to: undefined,
      mode: 'vector',
    });
    expect(logSpy.mock.calls.flat()).toContain('[2026-03-12 10:00] Kubernetes note');
  });

  it('prints compact output in hybrid mode', async () => {
    const results = [{
      file: '2026-03-12.md',
      lineStart: 8,
      lineEnd: 9,
      title: 'Release plan',
      body: 'Release plan summary',
      score: 1,
      createdAt: '2026-03-12T11:00:00.000Z',
    }];
    const cmd = new Search([], {} as any);
    (cmd as any).parse = jest.fn().mockResolvedValue({
      args: { query: 'release plan' },
      argv: ['release', 'plan'],
      flags: { limit: 2, verbose: false, json: false, from: undefined, to: undefined, mode: 'hybrid' },
    } as any);
    jest.spyOn(searchCore, 'searchNotesAsync').mockResolvedValue(results as any);
    const logSpy = jest.spyOn(console, 'log').mockImplementation();

    await cmd.run();

    expect(logSpy).toHaveBeenCalledWith('2026-03-12.md:8  Release plan summary');
  });

  it('falls back to args.query and skips duplicate verbose preview lines', async () => {
    const results = [{
      file: '2026-03-12.md',
      lineStart: 4,
      lineEnd: 4,
      title: 'Exact title',
      body: 'Exact title',
      score: 1,
      createdAt: '2026-03-12T08:00:00.000Z',
    }];
    const cmd = new Search([], {} as any);
    (cmd as any).parse = jest.fn().mockResolvedValue({
      args: { query: 'fallback query' },
      argv: [],
      flags: { limit: 1, verbose: true, json: false, from: undefined, to: undefined, mode: 'bm25' },
    } as any);
    jest.spyOn(searchCore, 'searchNotes').mockReturnValue(results as any);
    const logSpy = jest.spyOn(console, 'log').mockImplementation();

    await cmd.run();

    expect(searchCore.searchNotes).toHaveBeenCalledWith('fallback query', {
      limit: 1,
      from: undefined,
      to: undefined,
    });
    expect(logSpy).toHaveBeenCalledTimes(3);
  });
});
