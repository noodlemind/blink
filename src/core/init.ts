import * as fs from 'fs';
import PathService from './paths';

export async function init(): Promise<void> {
  const dirs = [
    PathService.instance.activeNotebook,
    PathService.instance.state,
    PathService.instance.recoveryDir,
    PathService.instance.templates,
  ];

  dirs.forEach((dir) => {
    if (!fs.existsSync(dir)) {
      fs.mkdirSync(dir, { recursive: true });
    }
  });
}
