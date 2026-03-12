import * as os from 'os';
import * as path from 'path';

export function resolveBlinkHome(): string {
  const home =
    process.env.BLINK_HOME
    ?? process.env.HOME
    ?? process.env.USERPROFILE
    ?? os.homedir();

  return process.env.BLINK_HOME ? home : path.join(home, 'blink');
}
