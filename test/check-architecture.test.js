import { test } from 'node:test';
import assert from 'node:assert';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

import {
  parseCargoTomlDeps,
  validateMetadataDependencies,
  validateSourceBoundaries,
  runArchitectureChecks,
} from '../scripts/check-architecture.js';

function createFakeRepo({
  cliForbidden = false,
  webForbidden = false,
  coreForbidden = false,
  missingToolchain = false,
} = {}) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-arch-test-'));
  for (const f of ['rust-toolchain.toml', 'clippy.toml', 'deny.toml']) {
    if (missingToolchain && f === 'rust-toolchain.toml') continue;
    fs.writeFileSync(path.join(root, f), '# test\n');
  }
  fs.mkdirSync(path.join(root, 'blink', 'src', 'cli'), { recursive: true });
  fs.mkdirSync(path.join(root, 'blink', 'src', 'web'), { recursive: true });
  fs.mkdirSync(path.join(root, 'crates', 'blink-core', 'src'), { recursive: true });

  fs.writeFileSync(
    path.join(root, 'blink', 'src', 'cli', 'app.rs'),
    cliForbidden ? 'use blink_index_sqlite::SqliteIndex;\n' : 'pub fn ok() {}\n',
  );
  fs.writeFileSync(
    path.join(root, 'blink', 'src', 'web', 'api.rs'),
    webForbidden ? 'use rusqlite::Connection;\n' : 'pub fn ok() {}\n',
  );
  fs.writeFileSync(
    path.join(root, 'crates', 'blink-core', 'src', 'lib.rs'),
    coreForbidden ? 'use serde_json::Value;\n' : 'pub fn core() {}\n',
  );
  return root;
}

test('parseCargoTomlDeps: extracts regular, target, subtable, dotted, and aliased dependency sections', () => {
  const toml = `
[package]
name = "blink-core"

[dependencies]
chrono = "0.4"
renamed = { package = "yaml-rust2", version = "0.10" } # inline comment
dotted.version = "1.0"
dotted.package = "real-dotted"

[dependencies.subdep]
version = "0.2"

[dependencies.subalias]
package = "real-subalias"
version = "0.3"

[target.'cfg(unix)'.dependencies]
libc = "0.2"

[target.'cfg(unix)'.dev-dependencies]
nix = "0.29"

[target.'cfg(windows)'.build-dependencies]
winres = "0.1"
`;
  assert.deepStrictEqual(parseCargoTomlDeps(toml), [
    'chrono',
    'yaml-rust2',
    'real-dotted',
    'subdep',
    'real-subalias',
    'libc',
    'nix',
    'winres',
  ]);
});

test('validateMetadataDependencies: accepts valid workspace graph and rejects violations', () => {
  const clean = {
    packages: [
      { name: 'blink-core', dependencies: [{ name: 'chrono' }, { name: 'yaml-rust2' }] },
      { name: 'blink-index-sqlite', dependencies: [{ name: 'blink-core' }, { name: 'rusqlite' }] },
      { name: 'blink-mcp', dependencies: [{ name: 'blink' }, { name: 'blink-core' }] },
    ],
  };
  assert.deepStrictEqual(validateMetadataDependencies(clean), []);

  const polluted = {
    packages: [
      { name: 'blink-core', dependencies: [{ name: 'rusqlite' }, { name: 'serde_json' }] },
      { name: 'blink-index-sqlite', dependencies: [{ name: 'blink' }] },
      { name: 'blink-mcp', dependencies: [{ name: 'rusqlite' }] },
    ],
  };
  const errs = validateMetadataDependencies(polluted);
  assert.strictEqual(errs.length, 4);
});

test('validateSourceBoundaries: detects CLI->sqlite leaks, web->sqlite leaks, core->serde_json leaks, and missing factory configs', () => {
  const okRoot = createFakeRepo();
  try {
    assert.deepStrictEqual(validateSourceBoundaries(okRoot), []);
  } finally {
    fs.rmSync(okRoot, { recursive: true, force: true });
  }

  const badCli = createFakeRepo({
    cliForbidden: true,
    webForbidden: true,
    coreForbidden: true,
    missingToolchain: true,
  });
  try {
    const errs = validateSourceBoundaries(badCli);
    assert.strictEqual(errs.length, 4);
  } finally {
    fs.rmSync(badCli, { recursive: true, force: true });
  }
});

test('runArchitectureChecks: passes on real workspace', () => {
  assert.doesNotThrow(() => runArchitectureChecks());
});
