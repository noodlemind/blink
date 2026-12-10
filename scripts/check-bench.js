#!/usr/bin/env node
import assert from 'node:assert';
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

const blinkHome = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-bench-'));
try {
  const result = spawnSync(binary, ['--json', 'bench'], {
    encoding: 'utf8',
    env: { ...process.env, BLINK_HOME: blinkHome },
    windowsHide: true,
    timeout: 60_000,
  });
  assert.ifError(result.error);
  assert.strictEqual(
    result.status,
    0,
    `${binary} --json bench failed (${result.status}): ${result.stderr || result.stdout}`,
  );
  const raw = (result.stdout || '').trim();
  assert.notStrictEqual(raw, '', 'bench --json produced empty output');
  const firstEnd = raw.indexOf('\n}');
  const reportText = firstEnd !== -1 ? raw.slice(0, firstEnd + 2) : raw;
  const report = JSON.parse(reportText);

  for (const field of ['capture_p95_ms', 'recall_p95_ms', 'startup_ms']) {
    assert.strictEqual(typeof report[field], 'number', `missing numeric ${field}`);
    assert.ok(Number.isFinite(report[field]), `non-finite ${field}`);
  }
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
    `bench gate passed (capture_p95=${report.capture_p95_ms.toFixed(2)}ms, recall_p95=${report.recall_p95_ms.toFixed(2)}ms, startup=${report.startup_ms.toFixed(2)}ms)`,
  );
} finally {
  fs.rmSync(blinkHome, { recursive: true, force: true });
}
