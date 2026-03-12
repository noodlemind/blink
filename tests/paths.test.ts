import * as os from 'os';
import * as path from 'path';
import PathService from '../src/core/paths';
import { ConfigService } from '../src/core/config';

describe('PathService', () => {
  afterEach(() => {
    delete (PathService as any).instanceRef;
    delete (ConfigService as any).instanceRef;
    delete process.env.BLINK_HOME;
  });

  it('uses BLINK_HOME for active notebook path', () => {
    process.env.BLINK_HOME = '/tmp/blink';
    ConfigService.instance.config.activeNotebook = 'work';

    const svc = PathService.instance;
    expect(svc.activeNotebook).toBe(path.join('/tmp/blink', 'notebooks', 'work'));
    expect(svc.historyFile).toBe(path.join('/tmp/blink', 'state', 'history'));
    expect(svc.recoveryDir).toBe(path.join('/tmp/blink', 'state', 'recovery'));
  });

  it('falls back to home directory', () => {
    ConfigService.instance.config.activeNotebook = 'active';

    const svc = PathService.instance;
    const expected = path.join(os.homedir(), 'blink', 'notebooks', 'active');
    expect(svc.activeNotebook).toBe(expected);
  });
});
