import * as fs from 'fs';
import * as path from 'path';
import PathService from './paths';

export class JsonIndex {
  private static instanceRef: JsonIndex;

  private backlinksPath: string;

  private tagsPath: string;

  private backlinks: Record<string, string[]>;

  private tags: Record<string, string[]>;

  private saveQueued = false;

  private constructor() {
    const dir = PathService.instance.activeNotebook;
    this.backlinksPath = path.join(dir, 'backlinks.json');
    this.tagsPath = path.join(dir, 'tags.json');
    this.backlinks = JsonIndex.readIndex(this.backlinksPath);
    this.tags = JsonIndex.readIndex(this.tagsPath);
  }

  public static get instance(): JsonIndex {
    if (!JsonIndex.instanceRef) {
      JsonIndex.instanceRef = new JsonIndex();
    }
    return JsonIndex.instanceRef;
  }

  private static readIndex(file: string): Record<string, string[]> {
    try {
      const raw = fs.readFileSync(file, 'utf8');
      const parsed = JSON.parse(raw);
      if (
        typeof parsed === 'object' &&
        parsed &&
        Object.values(parsed).every((v) => Array.isArray(v))
      ) {
        return parsed as Record<string, string[]>;
      }
    } catch {
      // ignore
    }
    return {};
  }

  private static atomicWrite(file: string, data: unknown): void {
    const tmp = `${file}.${process.pid}.tmp`;
    fs.writeFileSync(tmp, JSON.stringify(data, null, 2));
    fs.renameSync(tmp, file);
  }

  private save(): void {
    JsonIndex.atomicWrite(this.backlinksPath, this.backlinks);
    JsonIndex.atomicWrite(this.tagsPath, this.tags);
  }

  private queueSave(): void {
    if (!this.saveQueued) {
      this.saveQueued = true;
      process.nextTick(() => {
        this.save();
        this.saveQueued = false;
      });
    }
  }

  public addLink(from: string, to: string): void {
    const arr = this.backlinks[to] ?? [];
    if (!arr.includes(from)) arr.push(from);
    this.backlinks[to] = arr;
    this.queueSave();
  }

  public addTag(file: string, tag: string): void {
    const arr = this.tags[tag] ?? [];
    if (!arr.includes(file)) arr.push(file);
    this.tags[tag] = arr;
    this.queueSave();
  }

  public queryBacklinks(target: string): string[] {
    return this.backlinks[target] ?? [];
  }

  public queryTags(tag: string): string[] {
    return this.tags[tag] ?? [];
  }
}

export default JsonIndex;
