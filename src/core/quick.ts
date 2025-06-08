import * as fs from 'fs';
import DailyFileResolver from './daily.ts';

/**
 * Appends a single-line note to today's file with a timestamp.
 */
export async function quickCapture(noteBody: string): Promise<void> {
  const file = DailyFileResolver.today();
  const timestamp = new Date().toLocaleTimeString('en-US', {
    hour: '2-digit',
    minute: '2-digit',
    hour12: false,
  });

  fs.appendFileSync(file, `${timestamp} ${noteBody}\n`);
  console.log(`\u2713 note added to ${file}`); // ✓
}
