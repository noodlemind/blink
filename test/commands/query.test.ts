import Query from '../../src/commands/query';
import * as hybridCore from '../../src/core/hybrid';

describe('Query command', () => {
  afterEach(() => {
    jest.restoreAllMocks();
  });

  it('prints a friendly message when there are no results', async () => {
    const cmd = new Query([], {} as any);
    (cmd as any).parse = jest.fn().mockResolvedValue({
      args: { query: 'migration' },
      argv: ['migration'],
      flags: { limit: 10, verbose: false, json: false, from: undefined, to: undefined },
    } as any);
    jest.spyOn(hybridCore, 'hybridSearch').mockResolvedValue([]);
    const logSpy = jest.spyOn(console, 'log').mockImplementation();

    await cmd.run();

    expect(logSpy).toHaveBeenCalledWith('No results found.');
  });

  it('prints JSON results when requested', async () => {
    const results = [{
      file: '2026-03-12.md',
      lineStart: 2,
      lineEnd: 3,
      title: 'Migration plan',
      body: 'Migration plan',
      score: 1,
      createdAt: '2026-03-12T09:00:00.000Z',
    }];
    const cmd = new Query([], {} as any);
    (cmd as any).parse = jest.fn().mockResolvedValue({
      args: { query: 'migration' },
      argv: ['migration'],
      flags: { limit: 4, verbose: false, json: true, from: '2026-03-01', to: '2026-03-31' },
    } as any);
    jest.spyOn(hybridCore, 'hybridSearch').mockResolvedValue(results as any);
    const logSpy = jest.spyOn(console, 'log').mockImplementation();

    await cmd.run();

    expect(hybridCore.hybridSearch).toHaveBeenCalledWith('migration', {
      limit: 4,
      from: '2026-03-01',
      to: '2026-03-31',
    });
    expect(logSpy).toHaveBeenCalledWith(JSON.stringify(results, null, 2));
  });

  it('prints verbose and compact output modes', async () => {
    const results = [{
      file: '2026-03-12.md',
      lineStart: 6,
      lineEnd: 7,
      title: 'Release prep',
      body: 'Release prep\nfollow-up',
      score: 1,
      createdAt: '2026-03-12T12:00:00.000Z',
    }];
    const logSpy = jest.spyOn(console, 'log').mockImplementation();

    const verboseCmd = new Query([], {} as any);
    (verboseCmd as any).parse = jest.fn().mockResolvedValue({
      args: { query: 'release prep' },
      argv: ['release', 'prep'],
      flags: { limit: 5, verbose: true, json: false, from: undefined, to: undefined },
    } as any);
    jest.spyOn(hybridCore, 'hybridSearch').mockResolvedValueOnce(results as any);

    await verboseCmd.run();

    const compactCmd = new Query([], {} as any);
    (compactCmd as any).parse = jest.fn().mockResolvedValue({
      args: { query: 'release prep' },
      argv: ['release', 'prep'],
      flags: { limit: 5, verbose: false, json: false, from: undefined, to: undefined },
    } as any);
    jest.spyOn(hybridCore, 'hybridSearch').mockResolvedValueOnce(results as any);

    await compactCmd.run();

    expect(logSpy.mock.calls.flat()).toContain('[2026-03-12 12:00] Release prep');
    expect(logSpy).toHaveBeenCalledWith('2026-03-12.md:6  Release prep');
  });

  it('falls back to args.query and skips duplicate verbose previews', async () => {
    const results = [{
      file: '2026-03-12.md',
      lineStart: 9,
      lineEnd: 9,
      title: 'Exact title',
      body: 'Exact title',
      score: 1,
      createdAt: '2026-03-12T13:00:00.000Z',
    }];
    const cmd = new Query([], {} as any);
    (cmd as any).parse = jest.fn().mockResolvedValue({
      args: { query: 'fallback query' },
      argv: [],
      flags: { limit: 1, verbose: true, json: false, from: undefined, to: undefined },
    } as any);
    jest.spyOn(hybridCore, 'hybridSearch').mockResolvedValue(results as any);
    const logSpy = jest.spyOn(console, 'log').mockImplementation();

    await cmd.run();

    expect(hybridCore.hybridSearch).toHaveBeenCalledWith('fallback query', {
      limit: 1,
      from: undefined,
      to: undefined,
    });
    expect(logSpy).toHaveBeenCalledTimes(3);
  });
});
