import Embed from '../../src/commands/embed';
import * as copilot from '../../src/core/copilot';
import ConfigService from '../../src/core/config';
import { SqliteStore } from '../../src/core/store';

describe('Embed command', () => {
  afterEach(() => {
    jest.restoreAllMocks();
  });

  it('exits when the Copilot provider is not configured', async () => {
    const cmd = new Embed([], {} as any);
    (cmd as any).parse = jest.fn().mockResolvedValue({ flags: { force: false, 'batch-size': 10 } } as any);
    jest.spyOn(ConfigService, 'instance', 'get').mockReturnValue({
      load: () => ({ activeNotebook: 'active', provider: 'none' }),
    } as any);
    const logSpy = jest.spyOn(console, 'log').mockImplementation();

    await cmd.run();

    expect(logSpy).toHaveBeenCalledWith('Copilot provider not configured. Set provider to "copilot" in config.json.');
  });

  it('reports failed provider initialization', async () => {
    const cmd = new Embed([], {} as any);
    (cmd as any).parse = jest.fn().mockResolvedValue({ flags: { force: false, 'batch-size': 10 } } as any);
    jest.spyOn(ConfigService, 'instance', 'get').mockReturnValue({
      load: () => ({ activeNotebook: 'active', provider: 'copilot' }),
    } as any);
    jest.spyOn(copilot, 'initProvider').mockImplementation();
    jest.spyOn(copilot, 'getProvider').mockReturnValue(null);
    const logSpy = jest.spyOn(console, 'log').mockImplementation();

    await cmd.run();

    expect(logSpy).toHaveBeenCalledWith('Failed to initialize Copilot provider.');
  });

  it('reports when all notes are already embedded', async () => {
    const cmd = new Embed([], {} as any);
    (cmd as any).parse = jest.fn().mockResolvedValue({ flags: { force: false, 'batch-size': 10 } } as any);
    jest.spyOn(ConfigService, 'instance', 'get').mockReturnValue({
      load: () => ({ activeNotebook: 'active', provider: 'copilot' }),
    } as any);
    const provider = {
      isAuthenticated: () => true,
    };
    jest.spyOn(copilot, 'initProvider').mockImplementation();
    jest.spyOn(copilot, 'getProvider').mockReturnValue(provider as any);
    jest.spyOn(SqliteStore, 'instance', 'get').mockReturnValue({
      getUnembeddedDocIds: () => [],
      getAllActiveDocIds: () => [],
    } as any);
    const logSpy = jest.spyOn(console, 'log').mockImplementation();

    await cmd.run();

    expect(logSpy).toHaveBeenCalledWith('All notes are already embedded.');
  });

  it('authenticates and embeds documents in batches', async () => {
    const cmd = new Embed([], {} as any);
    (cmd as any).parse = jest.fn().mockResolvedValue({ flags: { force: true, 'batch-size': 2 } } as any);
    jest.spyOn(ConfigService, 'instance', 'get').mockReturnValue({
      load: () => ({ activeNotebook: 'active', provider: 'copilot' }),
    } as any);

    const provider = {
      isAuthenticated: jest.fn().mockReturnValue(false),
      startDeviceFlow: jest.fn().mockResolvedValue({
        verification_uri: 'https://github.com/login/device',
        user_code: 'ABCD-EFGH',
        device_code: 'device-code',
        interval: 1,
      }),
      pollForToken: jest.fn().mockResolvedValue('oauth-token'),
      embed: jest.fn().mockResolvedValue([[0.1], [0.2]]),
    };

    const store = {
      getAllActiveDocIds: () => [1, 2],
      getUnembeddedDocIds: () => [],
      getDocById: (id: number) => ({
        id,
        title: `doc ${id}`,
        body: `body ${id}`,
      }),
      insertEmbedding: jest.fn(),
    };

    jest.spyOn(copilot, 'initProvider').mockImplementation();
    jest.spyOn(copilot, 'getProvider').mockReturnValue(provider as any);
    jest.spyOn(SqliteStore, 'instance', 'get').mockReturnValue(store as any);
    const logSpy = jest.spyOn(console, 'log').mockImplementation();
    const stdoutSpy = jest.spyOn(process.stdout, 'write').mockImplementation(() => true);

    await cmd.run();

    expect(provider.startDeviceFlow).toHaveBeenCalled();
    expect(provider.pollForToken).toHaveBeenCalledWith('device-code', 1);
    expect(provider.embed).toHaveBeenCalledWith(['doc 1\nbody 1', 'doc 2\nbody 2']);
    expect(store.insertEmbedding).toHaveBeenCalledTimes(2);
    expect(logSpy).toHaveBeenCalledWith('Embedding 2 notes...');
    expect(stdoutSpy).toHaveBeenCalledWith('\r  2/2 embedded');
    expect(logSpy).toHaveBeenCalledWith('\n✓ embedded 2 notes');
  });

  it('tracks failed batches and retries on rate limits', async () => {
    const cmd = new Embed([], {} as any);
    (cmd as any).parse = jest.fn().mockResolvedValue({ flags: { force: false, 'batch-size': 1 } } as any);
    jest.spyOn(ConfigService, 'instance', 'get').mockReturnValue({
      load: () => ({ activeNotebook: 'active', provider: 'copilot' }),
    } as any);

    const provider = {
      isAuthenticated: jest.fn().mockReturnValue(true),
      embed: jest.fn().mockRejectedValue(new Error('429 rate limited')),
    };

    const store = {
      getAllActiveDocIds: () => [],
      getUnembeddedDocIds: () => [1],
      getDocById: () => ({
        id: 1,
        title: 'doc 1',
        body: 'body 1',
      }),
      insertEmbedding: jest.fn(),
    };

    jest.useFakeTimers();
    jest.spyOn(global.Math, 'random').mockReturnValue(0);
    jest.spyOn(copilot, 'initProvider').mockImplementation();
    jest.spyOn(copilot, 'getProvider').mockReturnValue(provider as any);
    jest.spyOn(SqliteStore, 'instance', 'get').mockReturnValue(store as any);
    const errorSpy = jest.spyOn(console, 'error').mockImplementation();
    const logSpy = jest.spyOn(console, 'log').mockImplementation();

    const runPromise = cmd.run();
    await jest.advanceTimersByTimeAsync(1000);
    await runPromise;

    expect(errorSpy).toHaveBeenCalledWith('\nBatch failed: 429 rate limited');
    expect(logSpy).toHaveBeenCalledWith('\n✓ embedded 0 notes, 1 failed');

    jest.useRealTimers();
  });

  it('logs non-Error batch failures without retrying', async () => {
    const cmd = new Embed([], {} as any);
    (cmd as any).parse = jest.fn().mockResolvedValue({ flags: { force: false, 'batch-size': 1 } } as any);
    jest.spyOn(ConfigService, 'instance', 'get').mockReturnValue({
      load: () => ({ activeNotebook: 'active', provider: 'copilot' }),
    } as any);

    const provider = {
      isAuthenticated: jest.fn().mockReturnValue(true),
      embed: jest.fn().mockRejectedValue('plain failure'),
    };

    const store = {
      getAllActiveDocIds: () => [],
      getUnembeddedDocIds: () => [1],
      getDocById: () => ({
        id: 1,
        title: 'doc 1',
        body: 'body 1',
      }),
      insertEmbedding: jest.fn(),
    };

    jest.spyOn(copilot, 'initProvider').mockImplementation();
    jest.spyOn(copilot, 'getProvider').mockReturnValue(provider as any);
    jest.spyOn(SqliteStore, 'instance', 'get').mockReturnValue(store as any);
    const errorSpy = jest.spyOn(console, 'error').mockImplementation();
    const logSpy = jest.spyOn(console, 'log').mockImplementation();

    await cmd.run();

    expect(errorSpy).toHaveBeenCalledWith('\nBatch failed: plain failure');
    expect(logSpy).toHaveBeenCalledWith('\n✓ embedded 0 notes, 1 failed');
  });
});
