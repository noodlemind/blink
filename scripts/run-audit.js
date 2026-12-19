#!/usr/bin/env node
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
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
      const next = argv[i + 1];
      if (!next || next.startsWith('-')) {
        throw new Error('missing value for --report');
      }
      opts.report = next;
      i += 1;
    } else if (arg.startsWith('--report=')) {
      const val = arg.slice('--report='.length);
      if (!val) {
        throw new Error('missing value for --report=');
      }
      opts.report = val;
    } else {
      throw new Error(`unknown flag: ${arg}`);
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
    shell: process.platform === 'win32' && cmd === 'npm.cmd',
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
    const capRes = spawnSync(binPath, ['++', 'audit root note'], {
      cwd: REPO_ROOT,
      env,
      encoding: 'utf8',
      stdio: 'pipe',
    });
    assert.equal(capRes.status, 0, `capture failed: ${capRes.stderr}`);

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

    const nbFiles = collectFilesRecursively(path.join(home, 'notebooks'));
    const nonMd = nbFiles.filter((f) => !f.endsWith('.md'));
    assert.deepEqual(nonMd, [], `Expected Markdown-only files under notebooks/, got: ${nonMd.join(', ')}`);
  } finally {
    fs.rmSync(tempRoot, { recursive: true, force: true });
  }
}

async function runWebCompanionSmoke(binPath) {
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-web-audit-'));
  const home = path.join(tempRoot, 'home');
  const cache = path.join(tempRoot, 'cache');
  fs.mkdirSync(home, { recursive: true });
  fs.mkdirSync(cache, { recursive: true });

  const env = { ...process.env, BLINK_HOME: home, BLINK_CACHE_DIR: cache };
  delete env.BLINK_NOTEBOOK;

  const child = spawn(binPath, ['web', '--port', '0', '--no-open'], {
    cwd: REPO_ROOT,
    env,
    stdio: ['ignore', 'pipe', 'pipe'],
    windowsHide: true,
  });

  let stdout = '';
  let stderr = '';
  child.stdout.on('data', (chunk) => {
    stdout += chunk.toString('utf8');
  });
  child.stderr.on('data', (chunk) => {
    stderr += chunk.toString('utf8');
  });

  try {
    const { serverUrl, bearerToken } = await new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        reject(new Error(`Timed out waiting for blink web URL.\nstdout:\n${stdout}\nstderr:\n${stderr}`));
      }, 10_000);

      const check = () => {
        const urlMatch = stdout.match(/url:\s+(http:\/\/127\.0\.0\.1:\d+\/\?token=[0-9a-f]+)/i);
        const tokenMatch = stdout.match(/^\s*token:\s+([0-9a-f]+)/im);
        if (urlMatch && tokenMatch) {
          clearTimeout(timer);
          resolve({ serverUrl: urlMatch[1], bearerToken: tokenMatch[1] });
        }
      };

      child.stdout.on('data', check);
      child.once('error', (err) => {
        clearTimeout(timer);
        reject(err);
      });
      child.once('exit', (code, signal) => {
        clearTimeout(timer);
        reject(new Error(`blink web exited early (${code ?? signal}):\n${stdout}\n${stderr}`));
      });
      check();
    });

    const parsed = new URL(serverUrl);
    assert.equal(parsed.hostname, '127.0.0.1');
    assert.ok(Number(parsed.port) > 0, `expected ephemeral loopback port, got ${parsed.port}`);
    const bootstrapToken = parsed.searchParams.get('token');
    assert.ok(bootstrapToken && bootstrapToken.length >= 32, 'expected bootstrap token in web URL');
    assert.ok(bearerToken && bearerToken.length >= 32, 'expected bearer token on stdout');
    assert.notEqual(bootstrapToken, bearerToken, 'bootstrap URL token must be distinct from bearer token');

    const baseUrl = parsed.origin;
    const unauth = await fetch(`${baseUrl}/api/meta`);
    assert.equal(unauth.status, 401, 'unauthenticated /api/meta must return 401');

    // One-time bootstrap token exchange sets cookie on first hit and cannot be replayed.
    const boot1 = await fetch(serverUrl, { redirect: 'manual' });
    assert.equal(boot1.status, 302);
    assert.ok(boot1.headers.get('set-cookie')?.includes('blink_session='), 'expected session cookie on first bootstrap');
    const boot2 = await fetch(serverUrl, { redirect: 'manual' });
    assert.equal(boot2.status, 200);
    assert.equal(boot2.headers.get('set-cookie'), null, 'replayed bootstrap URL must not issue cookie');

    const metaRes = await fetch(`${baseUrl}/api/meta`, {
      headers: { Authorization: `Bearer ${bearerToken}` },
    });
    assert.equal(metaRes.status, 200);
    const metaJson = await metaRes.json();
    assert.equal(metaJson.ok, true);
    assert.equal(metaJson.data.active_notebook, 'active');

    const marker = 'web companion smoke marker';
    const capRes = await fetch(`${baseUrl}/api/capture`, {
      method: 'POST',
      headers: {
        Authorization: `Bearer ${bearerToken}`,
        'Content-Type': 'application/json',
      },
      body: JSON.stringify({ text: marker }),
    });
    assert.equal(capRes.status, 200);
    const capJson = await capRes.json();
    assert.equal(capJson.ok, true);

    const dayRes = await fetch(`${baseUrl}/api/day`, {
      headers: { Authorization: `Bearer ${bearerToken}` },
    });
    assert.equal(dayRes.status, 200);
    const dayJson = await dayRes.json();
    assert.equal(dayJson.ok, true);
    assert.ok(
      dayJson.data.entries.some((entry) => entry.display.includes(marker)),
      'captured web marker missing from GET /api/day',
    );

    const exitPromise = new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        child.kill('SIGKILL');
        reject(new Error('blink web did not shut down cleanly within timeout'));
      }, 5_000);
      child.once('exit', (code, signal) => {
        clearTimeout(timer);
        resolve({ code, signal });
      });
    });
    child.kill(process.platform === 'win32' ? undefined : 'SIGINT');
    const exited = await exitPromise;
    if (process.platform !== 'win32') {
      assert.equal(exited.code, 0, `expected clean exit 0 on SIGINT, got ${JSON.stringify(exited)}`);
    }
  } finally {
    if (child.exitCode === null && child.signalCode === null) {
      child.kill('SIGKILL');
    }
    fs.rmSync(tempRoot, { recursive: true, force: true });
  }
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  const stages = [];
  let failed = false;

  const record = async (name, fn) => {
    const start = Date.now();
    try {
      const note = await fn();
      const ms = Date.now() - start;
      stages.push({ name, ok: true, ms, note: note || null });
      console.log(`PASS  ${name} (${ms}ms)${note ? ` — ${note}` : ''}`);
      return true;
    } catch (err) {
      const ms = Date.now() - start;
      failed = true;
      stages.push({ name, ok: false, ms, error: err.message });
      console.error(`FAIL  ${name} (${ms}ms): ${err.message}`);
      return false;
    }
  };

  if (!opts.quick) {
    await record('factory-check', () => {
      runCommandStep(npmCommand(), ['run', 'check']);
    });
  }

  await record('docs-and-pkg', () => {
    runCommandStep('node', ['scripts/audit-docs-and-pkg.js']);
  });

  const binPath = resolveReleaseBinary();
  let buildOk = true;
  if (!opts.quick || !fs.existsSync(binPath)) {
    buildOk = await record('release-build', () => {
      runCommandStep(npmCommand(), ['run', 'build:workspace']);
    });
  }

  if (buildOk && fs.existsSync(binPath)) {
    await record('live-store-invariants', () => {
      runLiveStoreInvariants(binPath);
    });

    await record('web-companion-smoke', () => runWebCompanionSmoke(binPath));

    if (process.platform === 'win32') {
      stages.push({ name: 'pty-tui-journeys', ok: true, ms: 0, note: 'skipped on win32' });
      console.log('SKIP  pty-tui-journeys (unsupported on win32)');
    } else {
      await record('pty-tui-journeys', () => {
        const res = runCommandStep('python3', ['scripts/verify-pty.py', '--binary', binPath]);
        return res.stdout.trim();
      });
    }

    await record('bench-gate', () => {
      const res = runCommandStep(npmCommand(), ['run', 'check:bench']);
      const line = res.stdout.trim().split(/\r?\n/).pop();
      return line;
    });
  } else {
    failed = true;
    console.error('SKIP  downstream binary stages (release-build failed or binary missing)');
  }

  if (opts.report) {
    const reportPath = path.resolve(REPO_ROOT, opts.report);
    fs.mkdirSync(path.dirname(reportPath), { recursive: true });
    fs.writeFileSync(
      reportPath,
      JSON.stringify({ ok: !failed, timestamp: new Date().toISOString(), stages }, null, 2) + '\n',
      'utf8',
    );
  }

  if (failed) {
    process.exit(1);
  }
}

main().catch((err) => {
  console.error(err.message);
  process.exit(1);
});
