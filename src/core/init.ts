import * as fs from 'fs';
import PathService from './paths';
import SqliteStore from './store';
import { registerPostWriteHook, type NoteRef } from './inbox';

function indexCapturedNote(noteRef: NoteRef, text: string): void {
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
}

export async function init(): Promise<void> {
  const dirs = [
    PathService.instance.activeNotebook,
    PathService.instance.state,
    PathService.instance.recoveryDir,
    PathService.instance.templates,
  ];

  dirs.forEach((dir) => {
    if (!fs.existsSync(dir)) {
      fs.mkdirSync(dir, { recursive: true });
    }
  });

  registerPostWriteHook(indexCapturedNote);
}
