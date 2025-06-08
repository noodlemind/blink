import * as fs from 'fs';
import * as path from 'path';
import PathService from './paths.ts';

export class DailyFileResolver {
  /**
   * Returns the full path of today's note file in the active notebook.
   * Creates the file with a markdown header if it does not exist.
   */
  public static today(): string {
    const dir = PathService.instance.activeNotebook;
    const date = new Date().toISOString().slice(0, 10); // YYYY-MM-DD
    const file = path.join(dir, `${date}.md`);

    if (!fs.existsSync(dir)) {
      fs.mkdirSync(dir, { recursive: true });
    }

    if (!fs.existsSync(file)) {
      fs.writeFileSync(file, `# ${date}\n`);
    }

    return file;
  }
}

export default DailyFileResolver;
