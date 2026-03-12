import { Command } from '@oclif/core';
import * as fs from 'fs';
import * as path from 'path';
import PathService from '../core/paths';
import SqliteStore from '../core/store';

const ENTRY_DELIMITER = '<!-- blink:entry -->';

interface ParsedEntry {
  title: string;
  body: string;
  lineStart: number;
  lineEnd: number;
}

function parseMarkdownEntries(content: string): ParsedEntry[] {
  const lines = content.split('\n');
  const entries: ParsedEntry[] = [];
  let currentBody: string[] = [];
  let currentStart = -1;

  lines.forEach((line, i) => {
    if (line.trim() === ENTRY_DELIMITER) {
      // Save previous entry if any
      if (currentStart >= 0 && currentBody.length > 0) {
        const body = currentBody.join('\n').trim();
        if (body) {
          const title = currentBody[0].trim().replace(/^#+\s*/, '').replace(/^\d{2}:\d{2}\s*/, '');
          entries.push({
            title: title.slice(0, 200),
            body,
            lineStart: currentStart + 1, // 1-indexed
            lineEnd: i, // 1-indexed, exclusive of delimiter line
          });
        }
      }
      currentStart = i;
      currentBody = [];
    } else if (currentStart >= 0) {
      currentBody.push(line);
    }
  });

  // Last entry
  if (currentStart >= 0 && currentBody.length > 0) {
    const body = currentBody.join('\n').trim();
    if (body) {
      const title = currentBody[0].trim().replace(/^#+\s*/, '').replace(/^\d{2}:\d{2}\s*/, '');
      entries.push({
        title: title.slice(0, 200),
        body,
        lineStart: currentStart + 1,
        lineEnd: lines.length,
      });
    }
  }

  return entries;
}

export default class Reindex extends Command {
  static description = 'rebuild the search index from existing markdown files';

  // eslint-disable-next-line class-methods-use-this
  async run(): Promise<void> {
    const notebookDir = PathService.instance.activeNotebook;
    const files = fs.readdirSync(notebookDir)
      .filter((f) => f.endsWith('.md'))
      .sort();

    if (files.length === 0) {
      console.log('No markdown files found in the active notebook.');
      return;
    }

    const store = SqliteStore.instance;

    store.beginTransaction();
    try {
      // Clear existing data and disable triggers for bulk insert
      store.deleteAll();
      store.disableTriggers();

      let totalEntries = 0;

      files.forEach((file) => {
        const filePath = path.join(notebookDir, file);
        const content = fs.readFileSync(filePath, 'utf8');
        const fileEntries = parseMarkdownEntries(content);

        // Extract date from filename (YYYY-MM-DD.md)
        const dateMatch = file.match(/^(\d{4}-\d{2}-\d{2})\.md$/);
        const createdAt = dateMatch ? `${dateMatch[1]}T00:00:00.000Z` : new Date().toISOString();

        fileEntries.forEach((entry) => {
          store.indexNote({
            path: filePath,
            title: entry.title,
            body: entry.body,
            lineStart: entry.lineStart,
            lineEnd: entry.lineEnd,
            createdAt,
          });
          totalEntries += 1;
        });
      });

      // Re-enable triggers and rebuild FTS
      store.enableTriggers();
      store.rebuildFts();
      store.commitTransaction();

      console.log(`\u2713 reindexed ${totalEntries} entries from ${files.length} files`);
    } catch (err) {
      store.rollbackTransaction();
      store.enableTriggers();
      throw err;
    }
  }
}

export { parseMarkdownEntries, ENTRY_DELIMITER };
