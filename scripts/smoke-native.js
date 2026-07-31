#!/usr/bin/env node
const assert = require('node:assert');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const defaultNativeBinary = path.join(
  'target',
  'release',
  process.platform === 'win32' ? 'blink.exe' : 'blink',
);
const useLauncher = process.argv[2] === '--launcher';
const binary = useLauncher
  ? process.execPath
  : path.resolve(process.argv[2] || defaultNativeBinary);
const prefixArgs = useLauncher ? [path.resolve('bin', 'blink.js')] : [];
const blinkHome = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-smoke-'));
const env = { ...process.env, BLINK_HOME: blinkHome };

function run(args, expected) {
  const commandArgs = [...prefixArgs, ...args];
  const result = spawnSync(binary, commandArgs, {
    encoding: 'utf8',
    env,
    windowsHide: true,
    timeout: 15_000,
  });
  const output = `${result.stdout || ''}${result.stderr || ''}`.trim();

  assert.ifError(result.error);
  assert.strictEqual(
    result.status,
    0,
    `${binary} ${commandArgs.join(' ')} failed (${result.status}): ${output}`,
  );
  assert.notStrictEqual(output, '', `${args.join(' ')} returned blank output`);
  if (expected) {
    assert.match(output, expected);
  }
  return output;
}

try {
  run(['--help'], /blink.+capture/i);
  run(['--version'], /^blink \d+\.\d+\.\d+$/);
  run(['++', 'cross-platform-smoke-note'], /✓|saved/);
  run(['search', 'cross-platform-smoke-note'], /cross-platform-smoke-note/);
  run(['todo', 'add', 'cross-platform-smoke-task'], /✓|saved/);
  run(['tasks'], /cross-platform-smoke-task/);
  run(['task', 'done', 'cross-platform-smoke-task'], /✓|saved/);
  run(['todo'], /no open items/);
  const mode = useLauncher ? 'npm launcher' : 'native';
  console.log(`${mode} smoke passed: ${process.platform}-${process.arch}`);
} finally {
  fs.rmSync(blinkHome, { recursive: true, force: true });
}
