import { inboxAppend, NoteRef } from './inbox';
import FallbackQueue, { QuickCapture } from './fallback';

export interface QuickCaptureResult {
  status: 'captured' | 'queued';
  noteRef?: NoteRef;
}

export async function captureQuickEntry(
  noteBody: string,
): Promise<QuickCaptureResult> {
  try {
    const noteRef = await inboxAppend(noteBody);
    return { status: 'captured', noteRef };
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
    return { status: 'queued' };
  }
}

/**
 * Appends a single-line note to today's file with a timestamp.
 */
export async function quickCapture(noteBody: string): Promise<void> {
  const result = await captureQuickEntry(noteBody);
  console.log(result.status === 'captured' ? '\u2713 captured' : '\u2713 queued');
}
