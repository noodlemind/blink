import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import JsonIndex from '../src/core/index';
import PathService from '../src/core/paths';
import ConfigService from '../src/core/config';

describe('JsonIndex', () => {
  let tmpDir: string;

  beforeEach(() => {
    tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-index-'));
    process.env.BLINK_HOME = tmpDir;
    delete (PathService as any).instanceRef;
    delete (ConfigService as any).instanceRef;
    delete (JsonIndex as any).instanceRef;
    fs.mkdirSync(path.join(tmpDir, 'notebooks', 'active'), { recursive: true });
  });

  afterEach(() => {
    fs.rmSync(tmpDir, { recursive: true, force: true });
    delete process.env.BLINK_HOME;
  });

  it('writes and queries tags and backlinks', async () => {
    const index = JsonIndex.instance;
    index.addLink('note1', 'NoteB');
    index.addTag('note1', 'tag1');
    await new Promise((r) => process.nextTick(r));

    const active = path.join(tmpDir, 'notebooks', 'active');
    const backlinks = JSON.parse(
      fs.readFileSync(path.join(active, 'backlinks.json'), 'utf8'),
    );
    const tags = JSON.parse(
      fs.readFileSync(path.join(active, 'tags.json'), 'utf8'),
    );

    expect(backlinks.NoteB).toEqual(['note1']);
    expect(tags.tag1).toEqual(['note1']);
    expect(index.queryBacklinks('NoteB')).toEqual(['note1']);
    expect(index.queryTags('tag1')).toEqual(['note1']);

    const tmpFiles = fs.readdirSync(active).filter((f) => f.endsWith('.tmp'));
    expect(tmpFiles).toHaveLength(0);
  });

  it('loads existing data on new instance', async () => {
    const first = JsonIndex.instance;
    first.addLink('a', 'b');
    first.addTag('a', 'x');
    await new Promise((r) => process.nextTick(r));

    delete (JsonIndex as any).instanceRef;
    const second = JsonIndex.instance;
    expect(second.queryBacklinks('b')).toEqual(['a']);
    expect(second.queryTags('x')).toEqual(['a']);
  });

  it('returns empty arrays for missing keys and dedupes entries', async () => {
    const index = JsonIndex.instance;
    index.addLink('n1', 'B');
    index.addLink('n1', 'B');
    index.addTag('n1', 't');
    index.addTag('n1', 't');
    await new Promise((r) => process.nextTick(r));

    expect(index.queryBacklinks('B')).toEqual(['n1']);
    expect(index.queryTags('t')).toEqual(['n1']);
    expect(index.queryBacklinks('none')).toEqual([]);
    expect(index.queryTags('missing')).toEqual([]);
  });

  it('handles corrupted index files gracefully', () => {
    const active = path.join(tmpDir, 'notebooks', 'active');
    fs.writeFileSync(path.join(active, 'backlinks.json'), 'not json');
    fs.writeFileSync(path.join(active, 'tags.json'), 'not json');
    delete (JsonIndex as any).instanceRef;

    const index = JsonIndex.instance;
    expect(index.queryBacklinks('anything')).toEqual([]);
    expect(index.queryTags('anything')).toEqual([]);
  });
});
