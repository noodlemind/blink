export class SessionContext {
  title: string;
  start: Date;
  buffer: string[];

  constructor(title: string) {
    this.title = title;
    this.start = new Date();
    this.buffer = [];
  }

  addLine(line: string): void {
    this.buffer.push(line);
  }
}

export async function startSession(
  title: string,
  input: NodeJS.ReadStream = process.stdin,
  output: NodeJS.WriteStream = process.stdout,
): Promise<SessionContext> {
  const ctx = new SessionContext(title);
  const rl = await import('node:readline');
  const interfaceInstance = rl.createInterface({ input, output, terminal: true });

  if (input.isTTY && input.setRawMode) {
    input.setRawMode(true);
  }

  interfaceInstance.on('line', (line: string) => {
    ctx.addLine(line);
  });

  await new Promise<void>((resolve) => {
    interfaceInstance.on('close', resolve);
  });

  if (input.isTTY && input.setRawMode) {
    input.setRawMode(false);
  }

  return ctx;
}
