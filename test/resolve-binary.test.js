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
