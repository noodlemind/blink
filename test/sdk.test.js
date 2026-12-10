import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import * as sdk from '../sdk/index.js';
import { BlinkClient, BlinkError, createClient, resolveBinary } from '../sdk/index.js';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, '..');
const BIN = resolveBinary();

test('sdk/index.js runtime exports match sdk/index.d.ts value declarations', () => {
  const dts = fs.readFileSync(path.join(REPO_ROOT, 'sdk', 'index.d.ts'), 'utf8');
  const declaredValues = new Set();
  const re = /^export declare (?:const|function|class)\s+([A-Za-z0-9_]+)/gm;
  let m;
  while ((m = re.exec(dts)) !== null) {
    declaredValues.add(m[1]);
  }
  const actualExports = new Set(Object.keys(sdk));
  assert.deepEqual(
    [...actualExports].sort(),
    [...declaredValues].sort(),
  );
});

test('BlinkClient throws E_BINARY_NOT_FOUND when no binary is available', async () => {
  const missing = createClient({ binary: null });
  await assert.rejects(
    () => missing.version(),
    (err) => err instanceof BlinkError && err.code === 'E_BINARY_NOT_FOUND',
  );
});

test('SDK live-binary integration: capture, search, doctor, reindex, full doc lifecycle, and batch', { skip: !BIN && 'no compiled blink binary present' }, async () => {
  const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-sdk-test-'));
  const home = path.join(tmpRoot, 'home');
  const cacheDir = path.join(tmpRoot, 'cache');
  fs.mkdirSync(home, { recursive: true });
  fs.mkdirSync(cacheDir, { recursive: true });

  const client = createClient({
    binary: BIN,
    home,
    cacheDir,
    notebook: 'project/sdk',
  });

  try {
    const ver = await client.version();
    assert.match(ver, /^blink \d+\.\d+\.\d+$/);

    // Capture single-line & multi-line notes
    const cap1 = await client.capture('sdk integration marker alpha');
    assert.ok(cap1.docid);
    assert.ok(cap1.rev);

    const cap2 = await client.capture('sdk parent line\n  - nested child line');
    assert.ok(cap2.filepath);

    const searchHits = await client.search('alpha', { limit: 5 });
    assert.ok(Array.isArray(searchHits) && searchHits.length >= 1);
    assert.ok(searchHits.some((h) => h.display.includes('alpha')));

    // Structured doc lifecycle
    const docOne = [
      '---',
      'id: plan/sdk-one',
      'title: "SDK Plan One"',
      'kind: plan',
      'status: draft',
      'tags: [sdk]',
      '---',
      '',
      'References [[SDK Spec Two]].',
      '',
    ].join('\n');

    const put1 = await client.doc.put('plans/p1.md', docOne, { expectRev: 'none' });
    assert.equal(put1.ok, true);
    assert.equal(put1.notebook, 'project/sdk');
    assert.equal(put1.content_trust, 'untrusted');
    assert.equal(put1.data.stable_id, 'plan/sdk-one');
    const rev1 = put1.data.rev;
    assert.ok(rev1 && rev1.length === 64);

    const docTwo = [
      '---',
      'id: spec/sdk-two',
      'title: "SDK Spec Two"',
      'kind: spec',
      'status: active',
      '---',
      '',
      'Referenced by plan.',
      '',
    ].join('\n');
    const put2 = await client.doc.put('specs/s2.md', docTwo, { expectRev: 'none' });
    assert.equal(put2.ok, true);

    // Get with backlinks
    const got2 = await client.doc.get('spec/sdk-two', { backlinks: true });
    assert.equal(got2.data.title, 'SDK Spec Two');
    assert.ok(got2.data.backlinks.length >= 1);

    // Amend
    const amended = await client.doc.amend('plan/sdk-one', {
      expectRev: rev1,
      set: { status: 'active' },
      add: { tags: ['verified'] },
    });
    assert.equal(amended.ok, true);
    const rev2 = amended.data.rev;
    assert.notEqual(rev2, rev1);

    // Stale CAS rev throws typed BlinkError E_CONFLICT
    await assert.rejects(
      () => client.doc.amend('plan/sdk-one', { expectRev: rev1, set: { status: 'stale' } }),
      (err) => err instanceof BlinkError && err.code === 'E_CONFLICT' && err.command === 'doc.amend',
    );

    // Missing target throws E_NOT_FOUND
    await assert.rejects(
      () => client.doc.get('does/not-exist'),
      (err) => err instanceof BlinkError && err.code === 'E_NOT_FOUND',
    );

    // List & Search
    const listed = await client.doc.list({ where: { status: 'active' }, limit: 10 });
    assert.equal(listed.data.results.length, 2);

    const found = await client.doc.search('Referenced', { where: { kind: 'spec' } });
    assert.equal(found.data.results.length, 1);
    assert.equal(found.data.results[0].stable_id, 'spec/sdk-two');

    // Links, Graph & Path
    const links = await client.doc.links('plan/sdk-one', { direction: 'out', depth: 1 });
    assert.ok(links.data.edges.length >= 1);

    const graph = await client.doc.graph({ orphans: true, dangling: true, cycles: true });
    assert.ok(graph.data.nodes.length >= 2);
    assert.ok(graph.data.edges.length >= 1);

    const shortest = await client.doc.path('plan/sdk-one', 'spec/sdk-two', { direction: 'out' });
    assert.equal(shortest.data.found, true);
    assert.equal(shortest.data.hops, 1);

    // Trail append + show
    const tr = await client.doc.trailAppend('plan/sdk-one', {
      op: 'review',
      actor: 'sdk-test',
      note: 'Checked via Node SDK',
    });
    assert.equal(tr.data.op, 'review');

    const trShow = await client.doc.trailShow('plan/sdk-one');
    assert.ok(trShow.data.events.some((ev) => ev.note === 'Checked via Node SDK'));

    // Supersede & Retire
    const v2 = [
      '---',
      'id: plan/sdk-one-v2',
      'title: "SDK Plan One v2"',
      'kind: plan',
      'status: active',
      '---',
      '',
      'Replacement plan.',
      '',
    ].join('\n');
    const sup = await client.doc.supersede('plan/sdk-one', v2, {
      expectRev: rev2,
      to: 'plans/p1-v2.md',
      opId: 'sdk-sup-1',
      actor: 'sdk-test',
      reason: 'upgrade',
    });
    assert.equal(sup.data.new_rel_path, 'plans/p1-v2.md');

    const ret = await client.doc.retire('spec/sdk-two', {
      expectRev: put2.data.rev,
      reason: 'done',
      actor: 'sdk-test',
    });
    assert.equal(ret.data.rel_path, 'specs/s2.md');

    // Notebooks & Batch
    const nbs = await client.doc.notebooks();
    assert.ok(nbs.data.notebooks.some((n) => n.name === 'project/sdk'));

    const batchRes = await client.batch([
      { id: 1, op: 'get', args: { target: 'plan/sdk-one-v2' } },
      { id: 2, op: 'list', args: { limit: 5 } },
    ]);
    assert.equal(batchRes.length, 2);
    assert.equal(batchRes[0].ok, true);
    assert.equal(batchRes[1].ok, true);

    // Reindex + Doctor verify
    await client.reindex();
    const docReport = await client.doctor({ verify: true });
    assert.equal(docReport.verification.ok, true);
    assert.equal(docReport.verification.duplicate_ids, 0);
  } finally {
    fs.rmSync(tmpRoot, { recursive: true, force: true });
  }
});
