import * as os from 'os';
import * as path from 'path';
import ConfigService from './config.js';

export class PathService {
  private static instanceRef: PathService;

  private constructor(private pathLib: typeof path = path) {}

  public static get instance(): PathService {
    if (!PathService.instanceRef) {
      PathService.instanceRef = new PathService();
    }
    return PathService.instanceRef;
  }

  public getBlinkHome(): string {
    return process.env.BLINK_HOME ?? this.pathLib.join(os.homedir(), 'blink');
  }

  public activeNotebookPath(): string {
    const slug = process.env.BLINK_NOTEBOOK ?? ConfigService.instance.config.activeNotebook;
    return this.pathLib.join(this.getBlinkHome(), 'notebooks', slug);
  }

  public archivePath(slug?: string): string {
    const target = slug ?? 'archive';
    return this.pathLib.join(this.getBlinkHome(), 'notebooks', target);
  }
}

export default PathService;
