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

test('auditReadme rejects docs/ links and broken relative links, allows public repo URLs', () => {
  const dir = makeTempRepo();
  try {
    writeFile(
      dir,
      'README.md',
      'See [install](docs/install.md) and [missing](nope.md) or https://github.com/noodlemind/blink.\n',
    );
    const bad = auditReadme(dir);
    assert.ok(bad.some((v) => v.includes('docs/')));
    assert.ok(bad.some((v) => v.includes('nope.md')));
    assert.ok(!bad.some((v) => v.includes('private')));

    writeFile(
      dir,
      'README.md',
      '# Blink\n\nInstall via `npm install -g @clype/blink` or https://github.com/noodlemind/blink.\n',
    );
    assert.deepEqual(auditReadme(dir), []);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('auditDocs catches stale SCHEMA_VERSION, missing paths (including test/ and platform/), and banned legacy terms', () => {
  const dir = makeTempRepo();
  try {
    writeFile(dir, 'crates/blink-index-sqlite/src/store.rs', 'pub const SCHEMA_VERSION: i32 = 9;\n');
    writeFile(
      dir,
      'docs/core-architecture.md',
      'Uses `SCHEMA_VERSION = 4` with `index.queue`, `crates/missing/src/foo.rs`, `test/missing.test.js`, and `platform/missing.scpt`.\n',
    );
    const violations = auditDocs(dir);
    assert.ok(violations.some((v) => v.includes('SCHEMA_VERSION = 4')));
    assert.ok(violations.some((v) => v.includes('index.queue')));
    assert.ok(violations.some((v) => v.includes('crates/missing/src/foo.rs')));
    assert.ok(violations.some((v) => v.includes('test/missing.test.js')));
    assert.ok(violations.some((v) => v.includes('platform/missing.scpt')));
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('auditVersionParity detects mismatch across package, Cargo, and release-please manifests', () => {
  const dir = makeTempRepo();
  try {
    writeFile(dir, 'package.json', JSON.stringify({ name: '@clype/blink', version: '0.13.0' }));
    writeFile(dir, 'Cargo.toml', '[workspace.package]\nversion = "0.13.0"\n');
    writeFile(dir, 'blink/Cargo.toml', '[package]\nname = "blink"\nversion = "0.12.0"\n');
    writeFile(dir, '.release-please-manifest.json', JSON.stringify({ '.': '0.13.0' }));
    const violations = auditVersionParity(dir);
    assert.equal(violations.length, 1);
    assert.match(violations[0], /Version mismatch/);

    writeFile(dir, 'blink/Cargo.toml', '[package]\nname = "blink"\nversion.workspace = true\n');
    writeFile(dir, '.release-please-manifest.json', JSON.stringify({ '.': '0.12.0' }));
    const rpViolations = auditVersionParity(dir);
    assert.equal(rpViolations.length, 1);
    assert.match(rpViolations[0], /\.release-please-manifest\.json=0\.12\.0/);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('auditFeatureMap catches undocumented slash/meet/CLI commands with word boundaries, missing sections, and missing paths', () => {
  const dir = makeTempRepo();
  try {
    writeFile(dir, '.agents/skills/blink-audit/SKILL.md', '# audit\n');
    writeFile(dir, '.agents/skills/blink-audit/features/README.md', '# Features\n');
    writeFile(
      dir,
      '.agents/skills/blink-audit/features/tui.md',
      '## Sub-features\n- `/notes` and `/today` and `web`\n## Owning files\n- `blink/missing.rs`\n',
    );
    writeFile(
      dir,
      'blink/src/cli/composer.rs',
      [
        'pub const SLASH_COMMANDS: &[SlashSpec] = &[ SlashSpec { name: "/note" }, SlashSpec { name: "/today" }, SlashSpec { name: "/nb" } ];',
        'pub const MEET_SLASH_COMMANDS: &[SlashSpec] = &[ SlashSpec { name: "/prep" } ];',
      ].join('\n'),
    );
    writeFile(
      dir,
      'blink/src/cli/route.rs',
      'const COMMANDS: &[&str] = &["web", "serve"];\n',
    );
    const violations = auditFeatureMap(dir);
    // `/notes` must not satisfy `/note` under word-boundary matching.
    assert.ok(violations.some((v) => v.includes('`/note`')));
    assert.ok(violations.some((v) => v.includes('`/nb`')));
    assert.ok(violations.some((v) => v.includes('`/prep`')));
    assert.ok(violations.some((v) => v.includes('`serve`')));
    assert.ok(!violations.some((v) => v.includes('`web`')));
    assert.ok(violations.some((v) => v.includes('blink/missing.rs')));
    assert.ok(violations.some((v) => v.includes('## Gotchas')));
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('runDocsAndPkgAudit passes on real repository', () => {
  assert.doesNotThrow(() => runDocsAndPkgAudit(path.resolve(__dirname, '..')));
});
