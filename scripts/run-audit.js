#!/usr/bin/env node
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, '..');

function parseArgs(argv) {
  const opts = { quick: false, report: null };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === '--quick') {
      opts.quick = true;
    } else if (arg === '--report') {
      opts.report = argv[i + 1] || null;
      i += 1;
    } else if (arg.startsWith('--report=')) {
      opts.report = arg.slice('--report='.length);
    }
  }
  return opts;
}

function npmCommand() {
  return process.platform === 'win32' ? 'npm.cmd' : 'npm';
}

function resolveReleaseBinary() {
  const exe = process.platform === 'win32' ? 'blink.exe' : 'blink';
  return path.join(REPO_ROOT, 'target', 'release', exe);
}

function runCommandStep(cmd, args, extraEnv = {}) {
  const res = spawnSync(cmd, args, {
    cwd: REPO_ROOT,
    env: { ...process.env, ...extraEnv },
    encoding: 'utf8',
    stdio: 'pipe',
  });
  if (res.error) {
    throw res.error;
  }
  if (res.status !== 0) {
    const detail = [res.stdout, res.stderr].filter(Boolean).join('\n').trim();
    throw new Error(`${cmd} ${args.join(' ')} exited ${res.status}:\n${detail}`);
  }
  return res;
}

function runBlinkJson(binPath, env, args, input = null) {
  const res = spawnSync(binPath, args, {
    cwd: REPO_ROOT,
    env,
    input,
    encoding: 'utf8',
    stdio: 'pipe',
  });
  if (res.error) {
    throw res.error;
  }
  if (res.status !== 0) {
    throw new Error(
      `blink ${args.join(' ')} exited ${res.status}:\n${res.stdout}\n${res.stderr}`,
    );
  }
  return {
    json: JSON.parse(res.stdout.trim()),
    stderr: res.stderr,
  };
}

function collectFilesRecursively(dirPath) {
  const out = [];
  if (!fs.existsSync(dirPath)) {
    return out;
  }
  for (const entry of fs.readdirSync(dirPath, { withFileTypes: true })) {
    const full = path.join(dirPath, entry.name);
    if (entry.isDirectory()) {
      out.push(...collectFilesRecursively(full));
    } else {
      out.push(full);
    }
  }
  return out;
}

function runLiveStoreInvariants(binPath) {
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-live-audit-'));
  const home = path.join(tempRoot, 'home');
  const cache = path.join(tempRoot, 'cache');
  fs.mkdirSync(home, { recursive: true });
  fs.mkdirSync(cache, { recursive: true });

  const env = { ...process.env, BLINK_HOME: home, BLINK_CACHE_DIR: cache };
  delete env.BLINK_NOTEBOOK;

  try {
    // 1. Capture root daily note
    const capRes = spawnSync(binPath, ['++', 'audit root note'], {
      cwd: REPO_ROOT,
      env,
      encoding: 'utf8',
      stdio: 'pipe',
    });
    assert.equal(capRes.status, 0, `capture failed: ${capRes.stderr}`);

    // 2. Structured doc lifecycle on project/audit notebook
    const v1 = [
      '---',
      'id: spec/one',
      'title: "Audit Spec v1"',
      'kind: spec',
      'status: draft',
      'tags: [audit]',
      '---',
      '',
      'Initial spec body.',
      '',
    ].join('\n');

    const putRes = runBlinkJson(
      binPath,
      env,
      ['--notebook', 'project/audit', '--json', 'doc', 'put', 'notes/spec.md', '--expect-rev', 'none'],
      v1,
    );
    assert.equal(putRes.json.ok, true);
    const rev1 = putRes.json.data.rev;
    assert.ok(typeof rev1 === 'string' && rev1.length === 64, 'expected sha256 rev');

    const amendRes = runBlinkJson(binPath, env, [
      '--notebook',
      'project/audit',
      '--json',
      'doc',
      'amend',
      'spec/one',
      '--expect-rev',
      rev1,
      '--set',
      'status=active',
    ]);
    assert.equal(amendRes.json.ok, true);
    const rev2 = amendRes.json.data.rev;

    const trailRes = runBlinkJson(
      binPath,
      env,
      ['--notebook', 'project/audit', '--json', 'doc', 'trail', 'append', 'spec/one', '--op', 'review', '--actor', 'audit'],
      'Verified live audit invariant',
    );
    assert.equal(trailRes.json.ok, true);

    const v2 = [
      '---',
      'id: spec/two',
      'title: "Audit Spec v2"',
      'kind: spec',
      'status: active',
      '---',
      '',
      'Superseded spec body.',
      '',
    ].join('\n');
    const supRes = runBlinkJson(
      binPath,
      env,
      [
        '--notebook',
        'project/audit',
        '--json',
        'doc',
        'supersede',
        'spec/one',
        '--expect-rev',
        rev2,
        '--to',
        'notes/spec-v2.md',
        '--op-id',
        'audit-sup-1',
      ],
      v2,
    );
    assert.equal(supRes.json.ok, true);

    const graphRes = runBlinkJson(binPath, env, [
      '--notebook',
      'project/audit',
      '--json',
      'doc',
      'graph',
      '--orphans',
      '--dangling',
      '--cycles',
    ]);
    assert.equal(graphRes.json.ok, true);

    // 3. Runtime verification + BLINK_TRACE=1 structured trace
    const docVerify = runBlinkJson(
      binPath,
      { ...env, BLINK_TRACE: '1' },
      ['--notebook', 'project/audit', '--json', 'doctor', '--verify'],
    );
    assert.equal(docVerify.json.verification.ok, true);
    const traceLines = docVerify.stderr
      .split(/\r?\n/)
      .map((l) => l.trim())
      .filter(Boolean);
    assert.ok(traceLines.length > 0, 'expected BLINK_TRACE=1 JSONL trace lines on stderr');
    for (const line of traceLines) {
      JSON.parse(line);
    }

    // 4. Verify notebooks/ contains strictly .md files
    const nbFiles = collectFilesRecursively(path.join(home, 'notebooks'));
    const nonMd = nbFiles.filter((f) => !f.endsWith('.md'));
    assert.deepEqual(nonMd, [], `Expected Markdown-only files under notebooks/, got: ${nonMd.join(', ')}`);
  } finally {
    fs.rmSync(tempRoot, { recursive: true, force: true });
  }
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  const stages = [];
  let failed = false;

  const record = (name, fn) => {
    const start = Date.now();
    try {
      const note = fn();
      const ms = Date.now() - start;
      stages.push({ name, ok: true, ms, note: note || null });
      console.log(`PASS  ${name} (${ms}ms)${note ? ` — ${note}` : ''}`);
    } catch (err) {
      const ms = Date.now() - start;
      failed = true;
      stages.push({ name, ok: false, ms, error: err.message });
      console.error(`FAIL  ${name} (${ms}ms): ${err.message}`);
    }
  };

  if (!opts.quick) {
    record('factory-check', () => {
      runCommandStep(npmCommand(), ['run', 'check']);
    });
  }

  record('docs-and-pkg', () => {
    runCommandStep('node', ['scripts/audit-docs-and-pkg.js']);
  });

  const binPath = resolveReleaseBinary();
  if (!opts.quick || !fs.existsSync(binPath)) {
    record('release-build', () => {
      runCommandStep(npmCommand(), ['run', 'build:workspace']);
    });
  }

  record('live-store-invariants', () => {
    runLiveStoreInvariants(binPath);
  });

  if (process.platform === 'win32') {
    stages.push({ name: 'pty-tui-journeys', ok: true, ms: 0, note: 'skipped on win32' });
    console.log('SKIP  pty-tui-journeys (unsupported on win32)');
  } else {
    record('pty-tui-journeys', () => {
      const res = runCommandStep('python3', ['scripts/verify-pty.py', '--binary', binPath]);
      return res.stdout.trim();
    });
  }

  record('bench-gate', () => {
    const res = runCommandStep(npmCommand(), ['run', 'check:bench']);
    const line = res.stdout.trim().split(/\r?\n/).pop();
    return line;
  });

  if (opts.report) {
    fs.writeFileSync(
      path.resolve(REPO_ROOT, opts.report),
      JSON.stringify({ ok: !failed, timestamp: new Date().toISOString(), stages }, null, 2) + '\n',
      'utf8',
    );
  }

  if (failed) {
    process.exit(1);
  }
}

main();
