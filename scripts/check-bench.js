#!/usr/bin/env node
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const defaultNativeBinary = path.join(
  'target',
  'release',
  process.platform === 'win32' ? 'blink.exe' : 'blink',
);
const binary = path.resolve(process.argv[2] || defaultNativeBinary);
const maxCaptureMs = Number(process.env.BLINK_BENCH_MAX_CAPTURE_MS || 250);
const maxRecallMs = Number(process.env.BLINK_BENCH_MAX_RECALL_MS || 250);
const maxStartupMs = Number(process.env.BLINK_BENCH_MAX_STARTUP_MS || 500);

const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-bench-'));
const blinkHome = path.join(tempRoot, 'home');
const blinkCache = path.join(tempRoot, 'cache');
fs.mkdirSync(blinkHome, { recursive: true });
fs.mkdirSync(blinkCache, { recursive: true });

const env = {
  ...process.env,
  BLINK_HOME: blinkHome,
  BLINK_CACHE_DIR: blinkCache,
};
delete env.BLINK_NOTEBOOK;

try {
  const result = spawnSync(binary, ['--json', 'bench'], {
    encoding: 'utf8',
    env,
    windowsHide: true,
    timeout: 60_000,
  });
  assert.ifError(result.error);
  assert.equal(
    result.status,
    0,
    `${binary} --json bench failed (${result.status}): ${result.stderr || result.stdout}`,
  );
  const raw = (result.stdout || '').trim();
  assert.notEqual(raw, '', 'bench --json produced empty output');
  const report = JSON.parse(raw);

  for (const field of ['capture_p95_ms', 'recall_p95_ms', 'startup_ms']) {
    assert.equal(typeof report[field], 'number', `missing numeric ${field}`);
    assert.ok(Number.isFinite(report[field]), `non-finite ${field}`);
  }
  assert.ok(report.quality && typeof report.quality === 'object', 'missing quality report');
  assert.equal(typeof report.quality.matched, 'number', 'missing numeric quality.matched');
  assert.equal(typeof report.quality.total, 'number', 'missing numeric quality.total');
  assert.ok(
    report.quality.matched > 0 && report.quality.matched === report.quality.total,
    `bench quality gate failed: matched=${report.quality.matched}/${report.quality.total}`,
  );
  assert.ok(
    report.capture_p95_ms < maxCaptureMs,
    `capture_p95_ms=${report.capture_p95_ms}ms exceeded threshold ${maxCaptureMs}ms`,
  );
  assert.ok(
    report.recall_p95_ms < maxRecallMs,
    `recall_p95_ms=${report.recall_p95_ms}ms exceeded threshold ${maxRecallMs}ms`,
  );
  assert.ok(
    report.startup_ms < maxStartupMs,
    `startup_ms=${report.startup_ms}ms exceeded threshold ${maxStartupMs}ms`,
  );
  console.log(
    `bench gate passed (capture_p95=${report.capture_p95_ms.toFixed(2)}ms, recall_p95=${report.recall_p95_ms.toFixed(2)}ms, startup=${report.startup_ms.toFixed(2)}ms, quality=${report.quality.matched}/${report.quality.total})`,
  );
} finally {
  fs.rmSync(tempRoot, { recursive: true, force: true });
}
