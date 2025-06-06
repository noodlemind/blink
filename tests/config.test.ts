import * as fs from 'fs';
import { ConfigService, defaultConfig } from '../src/core/config';

jest.mock('fs');

describe('ConfigService.load', () => {
  const mockedFs = fs as jest.Mocked<typeof fs>;

  afterEach(() => {
    jest.resetAllMocks();
    delete (ConfigService as any).instanceRef;
    delete process.env.BLINK_HOME;
  });

  it('returns defaults when config file is missing', () => {
    mockedFs.readFileSync.mockImplementation(() => {
      const err = new Error('ENOENT');
      (err as NodeJS.ErrnoException).code = 'ENOENT';
      throw err;
    });

    const cfg = ConfigService.instance.load();
    expect(cfg).toEqual(defaultConfig);
  });

  it('returns defaults when config file is invalid', () => {
    mockedFs.readFileSync.mockReturnValue('invalid json');

    const cfg = ConfigService.instance.load();
    expect(cfg).toEqual(defaultConfig);
  });

  it('loads config from file when valid', () => {
    mockedFs.readFileSync.mockReturnValue('{"activeNotebook":"work"}');

    const cfg = ConfigService.instance.load();
    expect(cfg).toEqual({ activeNotebook: 'work' });
  });

  it('respects BLINK_HOME environment variable', () => {
    process.env.BLINK_HOME = '/custom';
    mockedFs.readFileSync.mockReturnValue('{"activeNotebook":"env"}');

    const cfg = ConfigService.instance.load();
    expect(cfg).toEqual({ activeNotebook: 'env' });
  });
});
