import { inboxAppend } from './inbox';

/**
 * Appends a single-line note to today's file with a timestamp.
 */
export async function quickCapture(noteBody: string): Promise<void> {
  const noteRef = await inboxAppend(noteBody);
  console.log(`\u2713 note added to ${noteRef.filepath}`); // ✓
}
