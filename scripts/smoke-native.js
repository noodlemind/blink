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
const useLauncher = process.argv[2] === '--launcher';
const binary = useLauncher
  ? process.execPath
  : path.resolve(process.argv[2] || defaultNativeBinary);
const prefixArgs = useLauncher ? [path.resolve('bin', 'blink.js')] : [];
const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-smoke-'));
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
  assert.equal(
    result.status,
    0,
    `${binary} ${commandArgs.join(' ')} failed (${result.status}): ${output}`,
  );
  assert.notEqual(output, '', `${args.join(' ')} returned blank output`);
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
  fs.rmSync(tempRoot, { recursive: true, force: true });
}
