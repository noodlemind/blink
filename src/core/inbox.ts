import * as fs from 'fs';
import DailyFileResolver from './daily';

export interface NoteRef {
  id: string;
  timestamp: string;
  filepath: string;
  lineNumber: number;
}

export interface CaptureContext {
  cwd?: string;
  git?: string;
  window?: string;
}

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

  // Get current line count to determine line number of new note
  const currentContent = fs.existsSync(filepath) ? fs.readFileSync(filepath, 'utf8') : '';
  const lineNumber = currentContent.split('\n').filter(line => line.trim()).length + 1;

  // Generate a simple ID based on timestamp and line number
  const id = `${timestamp.replace(/[:.]/g, '')}-${lineNumber}`;

  // Append the note
  const noteEntry = `${displayTime} ${text}\n`;
  fs.appendFileSync(filepath, noteEntry);

  return {
    id,
    timestamp,
    filepath,
    lineNumber,
  };
}

/**
 * Appends text to the inbox without prepending a timestamp.
 * Useful for multi-line blocks that already contain their own header.
 */
export async function inboxAppendRaw(text: string, _ctx?: CaptureContext): Promise<NoteRef> {
  const filepath = DailyFileResolver.today();
  const timestamp = new Date().toISOString();

  const currentContent = fs.existsSync(filepath) ? fs.readFileSync(filepath, 'utf8') : '';
  const lineNumber = currentContent.split('\n').filter(line => line.trim()).length + 1;

  const id = `${timestamp.replace(/[:.]/g, '')}-${lineNumber}`;
  fs.appendFileSync(filepath, `${text}\n`);

  return {
    id,
    timestamp,
    filepath,
    lineNumber,
  };
}