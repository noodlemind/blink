import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import matter from 'gray-matter';
import Handlebars from 'handlebars';

export interface TemplateMeta {
  name: string;
  description?: string;
  [key: string]: unknown;
}

export interface LoadedTemplate {
  meta: TemplateMeta;
  body: string;
  render: (vars?: Record<string, unknown>) => string;
}

export class TemplateService {
  private static instanceRef: TemplateService;

  private templates = new Map<string, LoadedTemplate>();

  private constructor() {}

  public static get instance(): TemplateService {
    if (!TemplateService.instanceRef) {
      TemplateService.instanceRef = new TemplateService();
    }
    return TemplateService.instanceRef;
  }

  public loadAll(): void {
    const home = process.env.BLINK_HOME ?? path.join(os.homedir(), 'blink');
    const dir = path.join(home, 'templates');

    if (!fs.existsSync(dir)) return;

    const files = fs.readdirSync(dir).filter((f) => f.endsWith('.md'));
    files.forEach((file) => {
      const full = path.join(dir, file);
      const raw = fs.readFileSync(full, 'utf8');
      const { data, content } = matter(raw);
      const name = path.basename(file, '.md');
      const meta: TemplateMeta = {
        name,
        ...(typeof data === 'object' && data ? data : {}),
      } as TemplateMeta;
      const compiled = Handlebars.compile(content);
      this.templates.set(name, {
        meta,
        body: content,
        render: (vars = {}) => compiled(vars),
      });
    });
  }

  public get(name: string): LoadedTemplate | undefined {
    return this.templates.get(name);
  }

  public list(): LoadedTemplate[] {
    return Array.from(this.templates.values());
  }
}

export default TemplateService;
