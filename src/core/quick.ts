import { inboxAppend } from './inbox';
import FallbackQueue, { QuickCapture } from './fallback';

/**
 * Appends a single-line note to today's file with a timestamp.
 */
export async function quickCapture(noteBody: string): Promise<void> {
  try {
    const noteRef = await inboxAppend(noteBody);
    console.log(`\u2713 note added to ${noteRef.filepath}`);
  } catch (error: unknown) {
    console.error(
      'Failed to append note:',
      error instanceof Error ? error.message : String(error),
    );
    const entry: QuickCapture = {
      id: `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`,
      ts: new Date().toISOString(),
      text: noteBody,
      layer: 'user',
    };
    await FallbackQueue.instance.enqueue(entry);
    console.log('\u2713 note queued');
  }
}
