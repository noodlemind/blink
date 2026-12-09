const { test } = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {
  candidatePaths,
  resolveBinary,
  isSupported,
} = require('../scripts/resolve-binary');
const { launchNative } = require('../scripts/launch-native');
const { linkNativeBin, runPostinstall } = require('../scripts/link-native');

test('candidatePaths: bundled first, then dev fallbacks (unix)', () => {
  assert.deepStrictEqual(candidatePaths('darwin', 'arm64', '/r'), [
    path.join('/r', 'binaries', 'darwin-arm64', 'blink'),
    path.join('/r', 'target', 'release', 'blink'),
    path.join('/r', 'target', 'debug', 'blink'),
  ]);
});

test('candidatePaths: win32 uses blink.exe', () => {
  assert.strictEqual(
    candidatePaths('win32', 'x64', '/r')[0],
    path.join('/r', 'binaries', 'win32-x64', 'blink.exe'),
  );
});

test('resolveBinary: returns the bundled binary when present', () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-'));
  const dir = path.join(root, 'binaries', 'linux-x64');
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(path.join(dir, 'blink'), '');
  assert.strictEqual(
    resolveBinary({ platform: 'linux', arch: 'x64', root }),
    path.join(dir, 'blink'),
  );
});

test('resolveBinary: falls back to target/release in dev', () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-'));
  const dir = path.join(root, 'target', 'release');
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(path.join(dir, 'blink'), '');
  assert.strictEqual(
    resolveBinary({ platform: 'darwin', arch: 'arm64', root }),
    path.join(dir, 'blink'),
  );
});

test('resolveBinary: null when nothing present', () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-'));
  assert.strictEqual(
    resolveBinary({ platform: 'darwin', arch: 'arm64', root }),
    null,
  );
});

test('isSupported: known and unknown', () => {
  assert.ok(isSupported('darwin', 'arm64'));
  assert.ok(!isSupported('linux', 'arm64'));
});

test('launchNative: returns the native exit status', () => {
  const spawnSync = (binary, args, options) => {
    assert.strictEqual(binary, '/blink');
    assert.deepStrictEqual(args, ['--help']);
    assert.deepStrictEqual(options, { stdio: 'inherit' });
    return { status: 7, signal: null };
  };

  assert.strictEqual(
    launchNative('/blink', ['--help'], { spawnSync }),
    7,
  );
});

test('linkNativeBin: dev checkout is a no-op', () => {
  let touched = false;
  const fsMock = new Proxy({}, {
    get() {
      touched = true;
      return () => {
        throw new Error('dev checkout must not touch the filesystem');
      };
    },
  });
  const result = linkNativeBin({
    packageRoot: path.join(os.tmpdir(), 'blink-dev-checkout'),
    fs: fsMock,
    env: { npm_config_prefix: '/usr/local' },
    platform: 'darwin',
    arch: 'arm64',
    execPath: '/usr/local/bin/node',
  });
  assert.deepStrictEqual(result, { linked: false, reason: 'not-installed' });
  assert.strictEqual(touched, false);
  assert.doesNotThrow(() => runPostinstall());
});

test('linkNativeBin: replaces a Unix npm shim with the native binary', () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-link-'));
  const packageRoot = path.join(root, 'node_modules', '@clype', 'blink');
  const binary = path.join(packageRoot, 'binaries', 'darwin-arm64', 'blink');
  const blinkJs = path.join(packageRoot, 'bin', 'blink.js');
  const prefix = path.join(root, 'prefix');
  const shim = path.join(prefix, 'bin', 'blink');
  fs.mkdirSync(path.dirname(binary), { recursive: true });
  fs.mkdirSync(path.dirname(blinkJs), { recursive: true });
  fs.mkdirSync(path.dirname(shim), { recursive: true });
  fs.writeFileSync(binary, '#!/bin/sh\n');
  fs.writeFileSync(blinkJs, '#!/usr/bin/env node\n');
  fs.symlinkSync(blinkJs, shim);

  const result = linkNativeBin({
    packageRoot,
    platform: 'darwin',
    arch: 'arm64',
    env: { npm_config_prefix: prefix },
    scriptDir: path.join(packageRoot, 'scripts'),
    execPath: path.join(prefix, 'bin', 'node'),
  });

  assert.strictEqual(result.linked, true);
  assert.strictEqual(result.shim, shim);
  assert.strictEqual(result.target, binary);
  assert.strictEqual(fs.realpathSync(shim), fs.realpathSync(binary));
  assert.ok(fs.existsSync(blinkJs));
  fs.rmSync(root, { recursive: true, force: true });
});

test('linkNativeBin: does not replace a shim that points elsewhere', () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-link-other-'));
  const packageRoot = path.join(root, 'node_modules', '@clype', 'blink');
  const binary = path.join(packageRoot, 'binaries', 'darwin-arm64', 'blink');
  const other = path.join(root, 'other-blink');
  const shim = path.join(root, 'prefix', 'bin', 'blink');
  fs.mkdirSync(path.dirname(binary), { recursive: true });
  fs.mkdirSync(path.dirname(shim), { recursive: true });
  fs.writeFileSync(binary, 'native\n');
  fs.writeFileSync(other, 'other\n');
  fs.symlinkSync(other, shim);

  const result = linkNativeBin({
    packageRoot,
    platform: 'darwin',
    arch: 'arm64',
    env: { npm_config_prefix: path.join(root, 'prefix') },
    scriptDir: path.join(packageRoot, 'scripts'),
    execPath: '',
  });

  assert.strictEqual(result.linked, false);
  assert.strictEqual(result.reason, 'no-shim');
  assert.strictEqual(fs.realpathSync(shim), fs.realpathSync(other));
  fs.rmSync(root, { recursive: true, force: true });
});

test('linkNativeBin: symlink errors stay inside the helper', () => {
  const packageRoot = path.join(os.tmpdir(), 'node_modules', '@clype', 'blink-err');
  const binary = path.join(packageRoot, 'binaries', 'linux-x64', 'blink');
  const blinkJs = path.join(packageRoot, 'bin', 'blink.js');
  const shim = path.join(os.tmpdir(), 'prefix-err', 'bin', 'blink');
  const fsMock = {
    existsSync: (candidate) => candidate === binary,
    lstatSync: () => ({ isSymbolicLink: () => true, isFile: () => false }),
    realpathSync: (candidate) => (candidate === shim ? blinkJs : candidate),
    symlinkSync: () => {
      throw new Error('EPERM');
    },
    renameSync: () => {
      throw new Error('EPERM');
    },
    unlinkSync: () => {},
  };

  const result = linkNativeBin({
    packageRoot,
    platform: 'linux',
    arch: 'x64',
    env: { npm_config_prefix: path.join(os.tmpdir(), 'prefix-err') },
    scriptDir: path.join(packageRoot, 'scripts'),
    execPath: '',
    fs: fsMock,
  });
  assert.strictEqual(result.linked, false);
  assert.strictEqual(result.reason, 'error');
});

test('launchNative: reports process launch errors instead of failing silently', () => {
  const messages = [];
  const spawnSync = () => ({
    error: new Error('missing runtime'),
    status: null,
    signal: null,
  });

  assert.strictEqual(
    launchNative('/blink', [], {
      spawnSync,
      reportError: (message) => messages.push(message),
    }),
    1,
  );
  assert.match(messages[0], /failed to start native binary: missing runtime/);
});
