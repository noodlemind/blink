import * as fs from 'fs';
import * as path from 'path';
import * as os from 'os';
import { load as loadYaml } from 'js-yaml';
import Handlebars from 'handlebars';

export interface Template {
  name: string;
  metadata: Record<string, unknown>;
  render(context?: Record<string, unknown>): string;
}

export class TemplateService {
  private static instanceRef: TemplateService;

  private cache: Record<string, Template> = {};

  private constructor() {}

  public static get instance(): TemplateService {
    if (!TemplateService.instanceRef) {
      TemplateService.instanceRef = new TemplateService();
    }
    return TemplateService.instanceRef;
  }

  /**
   * Loads all templates from ~/blink/templates/*.md into memory.
   * Subsequent calls return cached templates.
   */
  public loadAll(): Record<string, Template> {
    if (Object.keys(this.cache).length > 0) {
      return this.cache;
    }

    const home = process.env.BLINK_HOME ?? path.join(os.homedir(), 'blink');
    const dir = path.join(home, 'templates');

    if (!fs.existsSync(dir)) return this.cache;

    const files = fs.readdirSync(dir).filter((f) => f.endsWith('.md'));

    files.forEach((file) => {
      const full = path.join(dir, file);
      const raw = fs.readFileSync(full, 'utf8');

      let metadata: Record<string, unknown> = {};
      let body = raw;
      const fm = raw.match(/^---\n([\s\S]*?)\n---\n?([\s\S]*)$/);
      if (fm) {
        try {
          metadata = (loadYaml(fm[1]) as Record<string, unknown>) || {};
        } catch {
          metadata = {};
        }
        body = fm[2];
      }

      const compiled = Handlebars.compile(body);
      const name = path.basename(file, '.md');
      this.cache[name] = {
        name,
        metadata,
        render: (ctx = {}) => compiled(ctx),
      };
    });

    return this.cache;
  }

  public get(name: string): Template | undefined {
    return this.cache[name];
  }
}

export default TemplateService;
