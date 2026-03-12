const CHARS_PER_TOKEN = 4;
const TOKEN_THRESHOLD = 500;
const MAX_CHUNK_TOKENS = 400;
const OVERLAP_TOKENS = 50;

export interface Chunk {
  text: string;
  startOffset: number;
  endOffset: number;
}

function estimateTokens(text: string): number {
  return Math.ceil(text.length / CHARS_PER_TOKEN);
}

export function needsChunking(text: string): boolean {
  return estimateTokens(text) > TOKEN_THRESHOLD;
}

export function chunkText(text: string): Chunk[] {
  if (!needsChunking(text)) {
    return [{ text, startOffset: 0, endOffset: text.length }];
  }

  const maxChars = MAX_CHUNK_TOKENS * CHARS_PER_TOKEN;
  const overlapChars = OVERLAP_TOKENS * CHARS_PER_TOKEN;
  const paragraphs = text.split(/\n\n+/);
  const chunks: Chunk[] = [];

  let currentText = '';
  let currentStart = 0;

  paragraphs.forEach((para, i) => {
    const paraWithSep = i > 0 ? `\n\n${para}` : para;

    if (currentText.length + paraWithSep.length > maxChars && currentText.length > 0) {
      chunks.push({
        text: currentText.trim(),
        startOffset: currentStart,
        endOffset: currentStart + currentText.length,
      });

      // Overlap: keep the tail of the current chunk
      const overlapText = currentText.slice(-overlapChars);
      currentStart = currentStart + currentText.length - overlapText.length;
      currentText = overlapText + paraWithSep;
    } else {
      currentText += paraWithSep;
    }
  });

  if (currentText.trim().length > 0) {
    chunks.push({
      text: currentText.trim(),
      startOffset: currentStart,
      endOffset: currentStart + currentText.length,
    });
  }

  return chunks;
}
