import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import {
  auditReadme,
  auditDocs,
  auditVersionParity,
  auditFeatureMap,
  runDocsAndPkgAudit,
} from '../scripts/audit-docs-and-pkg.js';

const __dirname = path.dirname(fileURLToPath(import.meta.url));

function makeTempRepo() {
  return fs.mkdtempSync(path.join(os.tmpdir(), 'blink-audit-test-'));
}

function writeFile(root, rel, content) {
  const full = path.join(root, rel);
  fs.mkdirSync(path.dirname(full), { recursive: true });
  fs.writeFileSync(full, content, 'utf8');
}

test('auditReadme rejects docs/ links and private repo URLs, accepts clean README', () => {
  const dir = makeTempRepo();
  try {
    writeFile(dir, 'README.md', 'See [install](docs/install.md) or https://github.com/noodlemind/blink.\n');
    const bad = auditReadme(dir);
    assert.ok(bad.some((v) => v.includes('docs/')));
    assert.ok(bad.some((v) => v.includes('noodlemind/blink')));

    writeFile(dir, 'README.md', '# Blink\n\nInstall via `npm install -g @clype/blink`.\n');
    assert.deepEqual(auditReadme(dir), []);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('auditDocs catches stale SCHEMA_VERSION, missing paths, and banned legacy terms', () => {
  const dir = makeTempRepo();
  try {
    writeFile(dir, 'crates/blink-index-sqlite/src/store.rs', 'pub const SCHEMA_VERSION: i32 = 9;\n');
    writeFile(
      dir,
      'docs/core-architecture.md',
      'Uses `SCHEMA_VERSION = 4` with `index.queue` and `crates/missing/src/foo.rs`.\n',
    );
    const violations = auditDocs(dir);
    assert.ok(violations.some((v) => v.includes('SCHEMA_VERSION = 4')));
    assert.ok(violations.some((v) => v.includes('index.queue')));
    assert.ok(violations.some((v) => v.includes('crates/missing/src/foo.rs')));
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('auditVersionParity detects mismatch across package and Cargo manifests', () => {
  const dir = makeTempRepo();
  try {
    writeFile(dir, 'package.json', JSON.stringify({ name: '@clype/blink', version: '0.11.0' }));
    writeFile(dir, 'Cargo.toml', '[workspace.package]\nversion = "0.11.0"\n');
    writeFile(dir, 'blink/Cargo.toml', '[package]\nname = "blink"\nversion = "0.10.0"\n');
    const violations = auditVersionParity(dir);
    assert.equal(violations.length, 1);
    assert.match(violations[0], /Version mismatch/);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('auditFeatureMap catches undocumented slash commands, missing sections, and missing paths', () => {
  const dir = makeTempRepo();
  try {
    writeFile(dir, '.agents/skills/blink-audit/SKILL.md', '# audit\n');
    writeFile(dir, '.agents/skills/blink-audit/features/README.md', '# Features\n');
    writeFile(
      dir,
      '.agents/skills/blink-audit/features/tui.md',
      '## Sub-features\n- `/today`\n## Owning files\n- `blink/missing.rs`\n',
    );
    writeFile(
      dir,
      'blink/src/cli/composer.rs',
      'pub const SLASH_COMMANDS: &[SlashSpec] = &[ SlashSpec { name: "/today" }, SlashSpec { name: "/nb" } ];\n',
    );
    const violations = auditFeatureMap(dir);
    assert.ok(violations.some((v) => v.includes('/nb')));
    assert.ok(violations.some((v) => v.includes('blink/missing.rs')));
    assert.ok(violations.some((v) => v.includes('## Gotchas')));
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('runDocsAndPkgAudit passes on real repository', () => {
  assert.doesNotThrow(() => runDocsAndPkgAudit(path.resolve(__dirname, '..')));
});
