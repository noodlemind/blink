import * as fs from 'fs';
import DailyFileResolver from './daily';

export interface NoteRef {
  id: string;
  timestamp: string;
  filepath: string;
  lineStart: number;
  lineEnd: number;
}

export interface CaptureContext {
  cwd?: string;
  git?: string;
  window?: string;
}

export type PostWriteHook = (noteRef: NoteRef, text: string) => void;

const postWriteHooks: PostWriteHook[] = [];

export function registerPostWriteHook(hook: PostWriteHook): void {
  if (postWriteHooks.includes(hook)) {
    return;
  }
  postWriteHooks.push(hook);
}

export function clearPostWriteHooks(): void {
  postWriteHooks.length = 0;
}

function firePostWriteHooks(noteRef: NoteRef, text: string): void {
  postWriteHooks.forEach((hook) => {
    try {
      hook(noteRef, text);
    } catch (err) {
      console.error(
        'Post-write hook failed:',
        err instanceof Error ? err.message : String(err),
      );
    }
  });
}

const ENTRY_DELIMITER = '<!-- blink:entry -->\n';

/**
 * Appends text to the inbox (today's daily file) with optional context.
 * Returns a reference to the created note.
 */
export async function inboxAppend(text: string, _ctx?: CaptureContext): Promise<NoteRef> {
  const filepath = DailyFileResolver.today();
  const timestamp = new Date().toISOString();
  const displayTime = new Date().toLocaleTimeString('en-US', {
    hour: '2-digit',
    minute: '2-digit',
    hour12: false,
  });

  const currentContent = fs.existsSync(filepath) ? fs.readFileSync(filepath, 'utf8') : '';
  const lineStart = currentContent ? currentContent.split('\n').length : 1;

  const id = `${timestamp.replace(/[:.]/g, '')}-${lineStart}`;

  const noteText = `${displayTime} ${text}`;
  const noteEntry = `${ENTRY_DELIMITER}${noteText}\n`;
  fs.appendFileSync(filepath, noteEntry);

  const lineEnd = lineStart + noteEntry.split('\n').length - 2;

  const noteRef: NoteRef = { id, timestamp, filepath, lineStart, lineEnd };
  firePostWriteHooks(noteRef, noteText);
  return noteRef;
}

/**
 * Appends text to the inbox without prepending a timestamp.
 * Useful for multi-line blocks that already contain their own header.
 */
export async function inboxAppendRaw(text: string, _ctx?: CaptureContext): Promise<NoteRef> {
  const filepath = DailyFileResolver.today();
  const timestamp = new Date().toISOString();

  const currentContent = fs.existsSync(filepath) ? fs.readFileSync(filepath, 'utf8') : '';
  const lineStart = currentContent ? currentContent.split('\n').length : 1;

  const id = `${timestamp.replace(/[:.]/g, '')}-${lineStart}`;
  const noteEntry = `${ENTRY_DELIMITER}${text}\n`;
  fs.appendFileSync(filepath, noteEntry);

  const lineEnd = lineStart + noteEntry.split('\n').length - 2;

  const noteRef: NoteRef = { id, timestamp, filepath, lineStart, lineEnd };
  firePostWriteHooks(noteRef, text);
  return noteRef;
}
