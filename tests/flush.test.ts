import Flush from '../src/commands/flush';

jest.mock('../src/core/fallback', () => {
  const flush = jest.fn();
  return { __esModule: true, default: { instance: { flush } }, __flushMock: flush };
});

import FallbackQueue from '../src/core/fallback';

const { __flushMock } = jest.requireMock('../src/core/fallback');

describe('flush command', () => {
  it('flushes queued notes and prints count', async () => {
    __flushMock.mockResolvedValueOnce(3);
    const logSpy = jest.spyOn(console, 'log').mockImplementation(() => {});

    await Flush.run([]);

    expect(__flushMock).toHaveBeenCalled();
    expect(logSpy).toHaveBeenCalledWith('\u2713 flushed 3 notes');

    logSpy.mockRestore();
  });
});
