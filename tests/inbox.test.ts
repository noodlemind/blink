import * as fs from 'fs';
import * as path from 'path';
import * as os from 'os';
import { inboxAppend, type NoteRef, type CaptureContext } from '../src/core/inbox';

describe('inboxAppend', () => {
  let tempDir: string;
  let originalBlinkHome: string | undefined;

  beforeEach(() => {
    // Create temp directory for testing
    tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-test-'));
    
    // Set BLINK_HOME to temp directory
    originalBlinkHome = process.env.BLINK_HOME;
    process.env.BLINK_HOME = tempDir;
  });

  afterEach(() => {
    // Cleanup
    if (fs.existsSync(tempDir)) {
      fs.rmSync(tempDir, { recursive: true, force: true });
    }
    
    // Restore original BLINK_HOME
    if (originalBlinkHome === undefined) {
      delete process.env.BLINK_HOME;
    } else {
      process.env.BLINK_HOME = originalBlinkHome;
    }
  });

  it('should append text to daily file and return NoteRef', async () => {
    const text = 'Test note content';
    const noteRef: NoteRef = await inboxAppend(text);

    expect(noteRef).toBeDefined();
    expect(noteRef.id).toBeDefined();
    expect(noteRef.timestamp).toBeDefined();
    expect(noteRef.filepath).toBeDefined();
    expect(noteRef.lineNumber).toBe(2); // Line 1 is header, line 2 is first note

    // Verify file contents
    const content = fs.readFileSync(noteRef.filepath, 'utf8');
    expect(content).toContain(text);
    expect(content).toMatch(/^# \d{4}-\d{2}-\d{2}\n\d{2}:\d{2} Test note content\n$/);
  });

  it('should handle multiple notes and increment line numbers', async () => {
    const firstNote = await inboxAppend('First note');
    const secondNote = await inboxAppend('Second note');

    expect(firstNote.lineNumber).toBe(2);
    expect(secondNote.lineNumber).toBe(3);
    expect(firstNote.filepath).toBe(secondNote.filepath);

    const content = fs.readFileSync(firstNote.filepath, 'utf8');
    expect(content).toContain('First note');
    expect(content).toContain('Second note');
  });

  it('should accept optional context parameter', async () => {
    const context: CaptureContext = {
      cwd: '/some/path',
      git: 'main',
      window: 'Terminal'
    };

    const noteRef = await inboxAppend('Note with context', context);
    
    expect(noteRef).toBeDefined();
    expect(noteRef.id).toBeDefined();
  });

  it('should generate unique IDs for different notes', async () => {
    const note1 = await inboxAppend('Note 1');
    const note2 = await inboxAppend('Note 2');

    expect(note1.id).not.toBe(note2.id);
  });

  it('should include proper timestamp format', async () => {
    const noteRef = await inboxAppend('Timestamp test');
    
    expect(noteRef.timestamp).toMatch(/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/);
  });

  it('should handle non-existent file by treating it as empty', async () => {
    // Create a completely fresh environment
    const isolatedTempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-isolated-'));
    const originalEnv = process.env.BLINK_HOME;
    
    try {
      // Set up isolated environment
      process.env.BLINK_HOME = isolatedTempDir;
      
      // Clear singleton instances to ensure fresh state
      delete (require('../src/core/paths').default as any).instanceRef;
      delete (require('../src/core/config').default as any).instanceRef;
      
      // Mock fs.existsSync to return false specifically for the markdown file
      const originalExistsSync = fs.existsSync;
      const existsSyncSpy = jest.spyOn(fs, 'existsSync').mockImplementation((path: fs.PathLike) => {
        const pathStr = path.toString();
        // Always return false for .md files to test the non-existent file branch
        if (pathStr.endsWith('.md')) {
          return false;
        }
        // Return true for directories (they need to exist for the test to work)
        return originalExistsSync(path);
      });
      
      // Also mock readFileSync to never be called since existsSync returns false
      const readFileSyncSpy = jest.spyOn(fs, 'readFileSync');
      
      const noteRef = await inboxAppend('First note in non-existent file');
      
      // When file doesn't exist, currentContent should be '', so lineNumber should be 1
      expect(noteRef.lineNumber).toBe(1);
      
      // Verify that existsSync was called for the .md file
      const mdFileChecks = existsSyncSpy.mock.calls.filter(call => 
        call[0].toString().endsWith('.md')
      );
      expect(mdFileChecks.length).toBeGreaterThan(0);
      
      // Verify readFileSync was NOT called since file doesn't exist
      const mdFileReads = readFileSyncSpy.mock.calls.filter(call => 
        call[0].toString().endsWith('.md')
      );
      expect(mdFileReads.length).toBe(0);
      
    } finally {
      jest.restoreAllMocks();
      fs.rmSync(isolatedTempDir, { recursive: true, force: true });
      if (originalEnv) {
        process.env.BLINK_HOME = originalEnv;
      } else {
        delete process.env.BLINK_HOME;
      }
      // Reset singletons
      delete (require('../src/core/paths').default as any).instanceRef;
      delete (require('../src/core/config').default as any).instanceRef;
    }
  });
});