export type SessionResult = 'continue' | 'end' | 'cancel';

export default class SessionContext {
  public readonly title: string;

  public readonly start: Date;

  public buffer: string[];

  public active: boolean;

  constructor(title: string) {
    this.title = title;
    this.start = new Date();
    this.buffer = [];
    this.active = true;
  }

  handleLine(line: string): SessionResult {
    const trimmed = line.trim();
    if (!trimmed.startsWith('/')) {
      this.buffer.push(line);
      return 'continue';
    }

    const [cmd, ...rest] = trimmed.slice(1).split(' ');
    switch (cmd) {
      case 'end':
        this.active = false;
        return 'end';
      case 'cancel':
        this.buffer = [];
        this.active = false;
        return 'cancel';
      case 'todo':
        this.modifyLast((txt) => `- [ ] ${txt}`);
        break;
      case 'tag':
        this.modifyLast((txt) => `${txt} #${rest.join(' ')}`.trim());
        break;
      case 'link':
        this.modifyLast((txt) => `${txt} [[${rest.join(' ')}]]`.trim());
        break;
      default:
        // treat unknown commands as literal text
        this.buffer.push(line);
        break;
    }
    return 'continue';
  }

  private modifyLast(mutator: (line: string) => string): void {
    if (this.buffer.length === 0) {
      this.buffer.push(mutator(''));
      return;
    }
    const idx = this.buffer.length - 1;
    this.buffer[idx] = mutator(this.buffer[idx]);
  }
}
