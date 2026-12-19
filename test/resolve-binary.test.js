import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import {
  candidatePaths,
  execName,
  resolveBinary,
  isSupported,
} from '../scripts/resolve-binary.js';
import { launchNative } from '../scripts/launch-native.js';

test('candidatePaths: bundled first, then dev fallbacks for host platform', () => {
  const exec = execName(process.platform);
  assert.deepEqual(candidatePaths(process.platform, process.arch, '/r'), [
    path.join('/r', 'binaries', `${process.platform}-${process.arch}`, exec),
    path.join('/r', 'target', 'release', exec),
    path.join('/r', 'target', 'debug', exec),
  ]);
});

test('candidatePaths: skips host target/ fallback when platform/arch mismatches', () => {
  const otherPlatform = process.platform === 'win32' ? 'linux' : 'win32';
  const exec = execName(otherPlatform);
  assert.deepEqual(candidatePaths(otherPlatform, 'x64', '/r'), [
    path.join('/r', 'binaries', `${otherPlatform}-x64`, exec),
  ]);
});

test('candidatePaths: win32 uses blink.exe', () => {
  assert.equal(
    candidatePaths('win32', 'x64', '/r')[0],
    path.join('/r', 'binaries', 'win32-x64', 'blink.exe'),
  );
});

test('resolveBinary: returns the bundled binary when present', () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-'));
  try {
    const dir = path.join(root, 'binaries', 'linux-x64');
    fs.mkdirSync(dir, { recursive: true });
    fs.writeFileSync(path.join(dir, 'blink'), '');
    assert.equal(
      resolveBinary({ platform: 'linux', arch: 'x64', root }),
      path.join(dir, 'blink'),
    );
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test('resolveBinary: falls back to target/release in dev for host platform', () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-'));
  try {
    const exec = execName(process.platform);
    const dir = path.join(root, 'target', 'release');
    fs.mkdirSync(dir, { recursive: true });
    fs.writeFileSync(path.join(dir, exec), '');
    assert.equal(
      resolveBinary({ platform: process.platform, arch: process.arch, root }),
      path.join(dir, exec),
    );
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test('resolveBinary: ignores directory at candidate path and cross-platform target/ fallback', () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-'));
  try {
    const otherPlatform = process.platform === 'linux' ? 'darwin' : 'linux';
    const otherArch = otherPlatform === 'darwin' ? 'arm64' : 'x64';
    fs.mkdirSync(path.join(root, 'binaries', `${otherPlatform}-${otherArch}`, 'blink'), {
      recursive: true,
    });
    fs.mkdirSync(path.join(root, 'target', 'release'), { recursive: true });
    fs.writeFileSync(path.join(root, 'target', 'release', 'blink'), '');

    assert.equal(
      resolveBinary({ platform: otherPlatform, arch: otherArch, root }),
      null,
    );
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test('resolveBinary: null when nothing present', () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-'));
  try {
    assert.equal(
      resolveBinary({ platform: 'darwin', arch: 'arm64', root }),
      null,
    );
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test('isSupported: known and unknown', () => {
  assert.ok(isSupported('darwin', 'arm64'));
  assert.ok(!isSupported('linux', 'arm64'));
});

test('launchNative: returns the native exit status and restores SIGINT listener', () => {
  const beforeCount = process.listenerCount('SIGINT');
  const spawnSync = (binary, args, options) => {
    assert.equal(binary, '/blink');
    assert.deepEqual(args, ['--help']);
    assert.deepEqual(options, { stdio: 'inherit' });
    assert.equal(process.listenerCount('SIGINT'), beforeCount + 1);
    return { status: 7, signal: null };
  };

  assert.equal(
    launchNative('/blink', ['--help'], { spawnSync }),
    7,
  );
  assert.equal(process.listenerCount('SIGINT'), beforeCount);
});

test('launchNative: exits 128 + signal when child terminates by signal', () => {
  const spawnSync = () => ({ status: null, signal: 'SIGINT' });
  assert.equal(
    launchNative('/blink', [], { spawnSync }),
    128 + os.constants.signals.SIGINT,
  );
});

test('launchNative: reports process launch errors instead of failing silently', () => {
  const messages = [];
  const spawnSync = () => ({
    error: new Error('missing runtime'),
    status: null,
    signal: null,
  });

  assert.equal(
    launchNative('/blink', [], {
      spawnSync,
      reportError: (message) => messages.push(message),
    }),
    1,
  );
  assert.match(messages[0], /failed to start native binary: missing runtime/);
});
