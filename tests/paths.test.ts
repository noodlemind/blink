import * as os from 'os';

function loadPathService(type: 'posix' | 'win32') {
  jest.resetModules();
  jest.doMock('path', () => jest.requireActual('path')[type]);
  // eslint-disable-next-line @typescript-eslint/no-var-requires
  const PathService = require('../src/core/paths').default as typeof import('../src/core/paths').default;
  // eslint-disable-next-line @typescript-eslint/no-var-requires
  const ConfigService = require('../src/core/config').default as typeof import('../src/core/config').default;
  const pathLib = jest.requireActual('path')[type];
  return { PathService, ConfigService, pathLib };
}

describe('PathService', () => {
  afterEach(() => {
    jest.resetModules();
    delete process.env.BLINK_HOME;
    delete process.env.BLINK_NOTEBOOK;
  });

  it('resolves paths on POSIX', () => {
    const { PathService, ConfigService, pathLib } = loadPathService('posix');
    process.env.BLINK_HOME = '/data/blink';
    ConfigService.instance.config = { activeNotebook: 'notes' } as any;

    expect(PathService.instance.getBlinkHome()).toBe('/data/blink');
    expect(PathService.instance.activeNotebookPath()).toBe(
      pathLib.join('/data/blink', 'notebooks', 'notes'),
    );
    expect(PathService.instance.archivePath('2024')).toBe(
      pathLib.join('/data/blink', 'notebooks', '2024'),
    );
  });

  it('uses BLINK_NOTEBOOK env when set', () => {
    const { PathService, ConfigService, pathLib } = loadPathService('posix');
    process.env.BLINK_HOME = '/data/blink';
    process.env.BLINK_NOTEBOOK = 'env';
    ConfigService.instance.config = { activeNotebook: 'cfg' } as any;

    expect(PathService.instance.activeNotebookPath()).toBe(
      pathLib.join('/data/blink', 'notebooks', 'env'),
    );
  });

  it('resolves paths on Windows', () => {
    const { PathService, ConfigService, pathLib } = loadPathService('win32');
    process.env.BLINK_HOME = 'C\\Blink';
    ConfigService.instance.config = { activeNotebook: 'work' } as any;

    expect(PathService.instance.activeNotebookPath()).toBe(
      pathLib.join('C\\Blink', 'notebooks', 'work'),
    );
    expect(PathService.instance.archivePath()).toBe(
      pathLib.join('C\\Blink', 'notebooks', 'archive'),
    );
  });

  it('defaults to homedir when BLINK_HOME unset', () => {
    const { PathService, ConfigService, pathLib } = loadPathService('posix');
    ConfigService.instance.config = { activeNotebook: 'active' } as any;
    const expectedHome = pathLib.join(os.homedir(), 'blink');

    expect(PathService.instance.getBlinkHome()).toBe(expectedHome);
  });
});
