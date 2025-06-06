import * as os from 'os';
import * as path from 'path';
import ConfigService from './config.ts';

export class PathService {
  private static instanceRef: PathService;

  private readonly root: string;

  private constructor() {
    this.root = process.env.BLINK_HOME ?? path.join(os.homedir(), 'blink');
  }

  public static get instance(): PathService {
    if (!PathService.instanceRef) {
      PathService.instanceRef = new PathService();
    }
    return PathService.instanceRef;
  }

  public get notebooks(): string {
    return path.join(this.root, 'notebooks');
  }

  public get activeNotebook(): string {
    const active = ConfigService.instance.config.activeNotebook;
    return path.join(this.notebooks, active);
  }
}

export default PathService;
