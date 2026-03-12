import Flush from '../src/commands/flush';
import * as inbox from '../src/core/inbox';
jest.mock('../src/core/fallback', () => {
  const flush = jest.fn();
  return {
    __esModule: true,
    default: { instance: { flush } },
    __flushMock: flush,
  };
});
const { __flushMock } = jest.requireMock('../src/core/fallback');

describe('flush command', () => {
  it('flushes queued notes and prints count', async () => {
    const inboxSpy = jest.spyOn(inbox, 'inboxAppend').mockResolvedValue({} as any);
    __flushMock.mockImplementationOnce(async (handler: (entry: any) => Promise<void>) => {
      await handler({ text: 'queued note', context: { cwd: '/tmp' } });
      return 3;
    });
    const logSpy = jest.spyOn(console, 'log').mockImplementation(() => {});

    await Flush.run([]);

    expect(__flushMock).toHaveBeenCalled();
    expect(inboxSpy).toHaveBeenCalledWith('queued note', { cwd: '/tmp' });
    expect(logSpy).toHaveBeenCalledWith('\u2713 flushed 3 notes');

    inboxSpy.mockRestore();
    logSpy.mockRestore();
  });
});
