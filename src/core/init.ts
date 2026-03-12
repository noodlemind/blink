import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import PathService from './paths';
import SqliteStore from './store';
import { registerPostWriteHook, type NoteRef } from './inbox';

/**
 * Ensures required Blink directories exist. Prints a banner only the first time.
 * Creates the SQLite index and registers the post-write hook for capture-time indexing.
 */
export async function init(): Promise<void> {
  const root = process.env.BLINK_HOME ?? path.join(os.homedir(), 'blink');

  const dirs = [
    PathService.instance.activeNotebook,
    path.join(root, 'templates'),
    path.join(root, 'recovery'),
  ];

  let firstRun = false;
  dirs.forEach((dir) => {
    if (!fs.existsSync(dir)) {
      fs.mkdirSync(dir, { recursive: true });
      firstRun = true;
    }
  });

  if (firstRun) {
    console.log('Welcome to Blink!');
  }

  // Initialize SQLite store (creates schema if needed)
  // This is a lazy singleton — the DB opens on first access.
  // Register the post-write hook so every capture indexes into SQLite.
  registerPostWriteHook((noteRef: NoteRef, text: string) => {
    try {
      const store = SqliteStore.instance;
      const title = text.split('\n')[0]
        .replace(/^#+\s*/, '')
        .replace(/^\d{2}:\d{2}\s*/, '')
        .slice(0, 200);

      store.indexNote({
        path: noteRef.filepath,
        title,
        body: text,
        lineStart: noteRef.lineStart,
        lineEnd: noteRef.lineEnd,
        createdAt: noteRef.timestamp,
      });
    } catch (err) {
      console.error(
        'Index write failed (note saved to file):',
        err instanceof Error ? err.message : String(err),
      );
    }
  });
}
