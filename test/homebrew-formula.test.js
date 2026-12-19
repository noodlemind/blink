import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import {
  parseSha256Sums,
  renderHomebrewFormula,
} from '../scripts/render-homebrew-formula.js';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, '..');

const SAMPLE_ARM = 'a'.repeat(64);
const SAMPLE_INTEL = 'b'.repeat(64);
const SAMPLE_LINUX = 'c'.repeat(64);

test('renderHomebrewFormula produces valid Homebrew formula with all 3 platforms', () => {
  const rb = renderHomebrewFormula({
    version: 'v0.12.1',
    sha256MacosArm64: SAMPLE_ARM.toUpperCase(),
    sha256MacosX64: SAMPLE_INTEL,
    sha256LinuxX64: SAMPLE_LINUX,
  });

  assert.match(rb, /^class Blink < Formula/m);
  assert.doesNotMatch(rb, /^\s*version\s+/m);
  assert.match(rb, /license "MIT"/);
  assert.match(rb, /homepage "https:\/\/github\.com\/noodlemind\/blink"/);
  assert.match(rb, /https:\/\/github\.com\/noodlemind\/blink\/releases\/download\/v0\.12\.1\/blink-macos-arm64/);
  assert.match(rb, /https:\/\/github\.com\/noodlemind\/blink\/releases\/download\/v0\.12\.1\/blink-macos-x86_64/);
  assert.match(rb, /https:\/\/github\.com\/noodlemind\/blink\/releases\/download\/v0\.12\.1\/blink-linux-x86_64/);
  assert.match(rb, new RegExp(`sha256 "${SAMPLE_ARM}"`));
  assert.match(rb, /bin\.install asset => "blink"/);
  assert.match(rb, /ENV\["BLINK_HOME"\]/);
  assert.match(rb, /ENV\["BLINK_CACHE_DIR"\]/);

  // Homebrew style lint checks on desc (<80 chars, no trailing period)
  const descMatch = rb.match(/desc "([^"]+)"/);
  assert.ok(descMatch);
  assert.ok(descMatch[1].length <= 80);
  assert.ok(!descMatch[1].endsWith('.'));
});

test('renderHomebrewFormula rejects invalid version or SHA-256 digests', () => {
  assert.throws(
    () => renderHomebrewFormula({
      version: 'latest',
      sha256MacosArm64: SAMPLE_ARM,
      sha256MacosX64: SAMPLE_INTEL,
      sha256LinuxX64: SAMPLE_LINUX,
    }),
    /invalid semver version/,
  );

  assert.throws(
    () => renderHomebrewFormula({
      version: '0.12.1',
      sha256MacosArm64: 'not-a-sha',
      sha256MacosX64: SAMPLE_INTEL,
      sha256LinuxX64: SAMPLE_LINUX,
    }),
    /invalid SHA-256/,
  );

  for (const badHomepage of [
    'http://github.com/noodlemind/blink',
    'https://github.com/noodlemind/blink" + eval',
    'https://github.com/noodlemind/blink#frag',
    'https://github.com/noodlemind/blink\\n',
  ]) {
    assert.throws(
      () => renderHomebrewFormula({
        version: '0.13.0',
        homepage: badHomepage,
        sha256MacosArm64: SAMPLE_ARM,
        sha256MacosX64: SAMPLE_INTEL,
        sha256LinuxX64: SAMPLE_LINUX,
      }),
      /invalid homepage URL/,
    );
  }

  for (const badRepo of [
    'noodlemind',
    'noodlemind/blink/extra',
    'noodlemind/blink"injection',
    '../noodlemind/blink',
  ]) {
    assert.throws(
      () => renderHomebrewFormula({
        version: '0.13.0',
        releaseRepo: badRepo,
        sha256MacosArm64: SAMPLE_ARM,
        sha256MacosX64: SAMPLE_INTEL,
        sha256LinuxX64: SAMPLE_LINUX,
      }),
      /invalid releaseRepo/,
    );
  }
});

test('parseSha256Sums and CLI --sums render Formula/blink.rb cleanly', () => {
  const sums = [
    `${SAMPLE_LINUX}  blink-linux-x86_64`,
    `${SAMPLE_ARM}  blink-macos-arm64`,
    `${SAMPLE_INTEL}  blink-macos-x86_64`,
    `${'d'.repeat(64)}  blink-windows-x86_64.exe`,
  ].join('\n');

  const map = parseSha256Sums(sums);
  assert.equal(map.get('blink-macos-arm64'), SAMPLE_ARM);

  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-brew-test-'));
  try {
    const sumsPath = path.join(tmp, 'SHA256SUMS.txt');
    const outPath = path.join(tmp, 'Formula', 'blink.rb');
    fs.writeFileSync(sumsPath, sums, 'utf8');

    const res = spawnSync(
      process.execPath,
      [
        path.join(REPO_ROOT, 'scripts', 'render-homebrew-formula.js'),
        '--version',
        '0.12.1',
        '--sums',
        sumsPath,
        '--out',
        outPath,
      ],
      { encoding: 'utf8' },
    );
    assert.equal(res.status, 0, res.stderr);
    const out = fs.readFileSync(outPath, 'utf8');
    assert.match(out, /class Blink < Formula/);
    assert.match(out, new RegExp(SAMPLE_ARM));
    assert.match(out, new RegExp(SAMPLE_INTEL));
    assert.match(out, new RegExp(SAMPLE_LINUX));
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});
