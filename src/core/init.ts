import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import PathService from './paths.ts';

/**
 * Ensures required Blink directories exist. Prints a banner only the first time.
 */
export async function init(): Promise<void> {
  const root = process.env.BLINK_HOME ?? path.join(os.homedir(), 'blink');

  const dirs = [
    PathService.instance.activeNotebook,
    path.join(root, 'templates'),
    path.join(root, 'recovery'),
  ];

  let firstRun = false;
  dirs.forEach((dir) => {
    if (!fs.existsSync(dir)) {
      fs.mkdirSync(dir, { recursive: true });
      firstRun = true;
    }
  });

  if (firstRun) {
    console.log('Welcome to Blink!');
  }
}
