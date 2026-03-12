import * as os from 'os';
import * as path from 'path';
import { resolveBlinkHome } from '../src/core/home';

describe('resolveBlinkHome', () => {
  const originalBlinkHome = process.env.BLINK_HOME;
  const originalHome = process.env.HOME;
  const originalUserProfile = process.env.USERPROFILE;

  afterEach(() => {
    if (originalBlinkHome === undefined) {
      delete process.env.BLINK_HOME;
    } else {
      process.env.BLINK_HOME = originalBlinkHome;
    }

    if (originalHome === undefined) {
      delete process.env.HOME;
    } else {
      process.env.HOME = originalHome;
    }

    if (originalUserProfile === undefined) {
      delete process.env.USERPROFILE;
    } else {
      process.env.USERPROFILE = originalUserProfile;
    }

    jest.restoreAllMocks();
  });

  it('returns BLINK_HOME verbatim when set', () => {
    process.env.BLINK_HOME = '/tmp/blink-home';
    delete process.env.HOME;
    delete process.env.USERPROFILE;

    expect(resolveBlinkHome()).toBe('/tmp/blink-home');
  });

  it('falls back to USERPROFILE before os.homedir', () => {
    delete process.env.BLINK_HOME;
    delete process.env.HOME;
    process.env.USERPROFILE = '/tmp/profile-home';

    expect(resolveBlinkHome()).toBe(path.join('/tmp/profile-home', 'blink'));
  });

  it('falls back to os.homedir when no env override exists', () => {
    delete process.env.BLINK_HOME;
    delete process.env.HOME;
    delete process.env.USERPROFILE;

    expect(resolveBlinkHome()).toBe(path.join(os.homedir(), 'blink'));
  });
});
