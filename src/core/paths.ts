import * as os from 'os';
import * as path from 'path';
import ConfigService from './config';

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

  public get templates(): string {
    return path.join(this.root, 'templates');
  }

  public get state(): string {
    return path.join(this.root, 'state');
  }

  public get historyFile(): string {
    return path.join(this.state, 'history');
  }

  public get promptSeenFile(): string {
    return path.join(this.state, 'prompt-seen');
  }

  public get recoveryDir(): string {
    return path.join(this.state, 'recovery');
  }

  public get legacyRecoveryDir(): string {
    return path.join(this.root, 'recovery');
  }

  public get activeNotebook(): string {
    const active = ConfigService.instance.config.activeNotebook;
    return path.join(this.notebooks, active);
  }
}

export default PathService;
