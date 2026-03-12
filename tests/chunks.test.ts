import { needsChunking, chunkText } from '../src/core/chunks';

describe('chunks', () => {
  it('needsChunking returns false for short text', () => {
    expect(needsChunking('hello world')).toBe(false);
  });

  it('needsChunking returns true for long text', () => {
    // 500 tokens * 4 chars/token = 2000 chars
    const longText = 'a'.repeat(2001);
    expect(needsChunking(longText)).toBe(true);
  });

  it('chunkText returns single chunk for short text', () => {
    const text = 'short note about cats';
    const chunks = chunkText(text);

    expect(chunks).toHaveLength(1);
    expect(chunks[0].text).toBe(text);
    expect(chunks[0].startOffset).toBe(0);
    expect(chunks[0].endOffset).toBe(text.length);
  });

  it('chunkText splits long text into multiple chunks', () => {
    // Create text that exceeds 500 tokens (2000 chars)
    const paragraphs = [];
    for (let i = 0; i < 20; i += 1) {
      paragraphs.push(`Paragraph ${i}: ${'x'.repeat(150)}`);
    }
    const text = paragraphs.join('\n\n');

    const chunks = chunkText(text);
    expect(chunks.length).toBeGreaterThan(1);

    // All chunks should have content
    chunks.forEach((chunk) => {
      expect(chunk.text.length).toBeGreaterThan(0);
    });
  });

  it('chunkText creates overlapping chunks', () => {
    const paragraphs = [];
    for (let i = 0; i < 20; i += 1) {
      paragraphs.push(`Paragraph ${i}: ${'word '.repeat(80)}`);
    }
    const text = paragraphs.join('\n\n');

    const chunks = chunkText(text);
    expect(chunks.length).toBeGreaterThan(1);

    // Check that consecutive chunks overlap (second chunk starts before first chunk ends)
    for (let i = 1; i < chunks.length; i += 1) {
      expect(chunks[i].startOffset).toBeLessThan(chunks[i - 1].endOffset);
    }
  });

  it('chunkText preserves paragraph boundaries', () => {
    const paragraphs = [];
    for (let i = 0; i < 15; i += 1) {
      paragraphs.push(`This is paragraph ${i} with some content to make it longer.`);
    }
    const text = paragraphs.join('\n\n');

    // If under threshold, single chunk
    if (!needsChunking(text)) {
      const chunks = chunkText(text);
      expect(chunks).toHaveLength(1);
      return;
    }

    const chunks = chunkText(text);
    // Each chunk should not start/end mid-word (paragraphs split on \n\n)
    chunks.forEach((chunk) => {
      expect(chunk.text.trim()).toBe(chunk.text);
    });
  });

  it('chunkText handles text with no paragraph breaks', () => {
    const text = 'a'.repeat(3000);
    const chunks = chunkText(text);

    // Single long paragraph — should still produce a single chunk
    // because the paragraph can't be split further
    expect(chunks.length).toBeGreaterThanOrEqual(1);
    // The full text should be covered
    expect(chunks[0].text).toBe(text);
  });
});
