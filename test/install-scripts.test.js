import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, '..');

test('scripts/install.sh passes POSIX shell syntax check (sh -n)', { skip: process.platform === 'win32' }, () => {
  const res = spawnSync('sh', ['-n', path.join(REPO_ROOT, 'scripts', 'install.sh')], {
    encoding: 'utf8',
  });
  assert.equal(res.status, 0, res.stderr);
});

test('installers enforce SHA256SUMS.txt verification and safety checks', () => {
  const sh = fs.readFileSync(path.join(REPO_ROOT, 'scripts', 'install.sh'), 'utf8');
  assert.match(sh, /SHA256SUMS\.txt/);
  assert.match(sh, /sha256sum|shasum/);
  assert.match(sh, /BLINK_SKIP_CHECKSUM/);
  assert.match(sh, /trap cleanup EXIT INT TERM HUP/);
  assert.match(sh, /chmod 0755/);
  assert.match(sh, /v0\.13\.0/);

  const ps1 = fs.readFileSync(path.join(REPO_ROOT, 'scripts', 'install.ps1'), 'utf8');
  assert.match(ps1, /SHA256SUMS\.txt/);
  assert.match(ps1, /Get-FileHash/);
  assert.match(ps1, /BLINK_SKIP_CHECKSUM/);
  assert.match(ps1, /-bor\s+\[Net\.SecurityProtocolType\]::Tls12/);
  assert.match(ps1, /NewGuid\(\)/);
  assert.match(ps1, /LOCALAPPDATA/);
  assert.match(ps1, /\$pathEntries\s+-notcontains/);
  assert.match(ps1, /v0\.13\.0/);
});

test('scripts/install.sh installs on valid SHA-256 and fails closed on mismatch', { skip: process.platform === 'win32' }, () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-installer-test-'));
  try {
    const releaseDir = path.join(tmp, 'release');
    const mockBin = path.join(tmp, 'mock-bin');
    const installDirOk = path.join(tmp, 'install-ok');
    const installDirBad = path.join(tmp, 'install-bad');
    fs.mkdirSync(releaseDir, { recursive: true });
    fs.mkdirSync(mockBin, { recursive: true });

    const payload = Buffer.from('#!/bin/sh\necho "blink mock"\n', 'utf8');
    const digest = createHash('sha256').update(payload).digest('hex');

    // Write payload for all unix assets supported by install.sh
    const assets = ['blink-macos-arm64', 'blink-macos-x86_64', 'blink-linux-x86_64'];
    const sumsLines = [];
    for (const asset of assets) {
      fs.writeFileSync(path.join(releaseDir, asset), payload);
      sumsLines.push(`${digest}  ${asset}`);
    }
    fs.writeFileSync(path.join(releaseDir, 'SHA256SUMS.txt'), `${sumsLines.join('\r\n')}\r\n`, 'utf8');

    // Mock curl that serves files from BLINK_MOCK_RELEASE_DIR
    const curlPath = path.join(mockBin, 'curl');
    fs.writeFileSync(
      curlPath,
      [
        '#!/usr/bin/env sh',
        'out=""',
        'url=""',
        'while [ "$#" -gt 0 ]; do',
        '  case "$1" in',
        '    -o) out="$2"; shift 2 ;;',
        '    http://*|https://*) url="$1"; shift 1 ;;',
        '    *) shift 1 ;;',
        '  esac',
        'done',
        'base=$(basename "$url")',
        'cp "$BLINK_MOCK_RELEASE_DIR/$base" "$out"',
      ].join('\n') + '\n',
      { mode: 0o755 },
    );

    const env = {
      ...process.env,
      PATH: `${mockBin}:${process.env.PATH}`,
      BLINK_MOCK_RELEASE_DIR: releaseDir,
      BLINK_INSTALL_DIR: installDirOk,
    };

    const okRes = spawnSync('sh', [path.join(REPO_ROOT, 'scripts', 'install.sh')], {
      env,
      encoding: 'utf8',
    });
    assert.equal(okRes.status, 0, `${okRes.stdout}\n${okRes.stderr}`);
    const installed = path.join(installDirOk, 'blink');
    assert.ok(fs.existsSync(installed));
    assert.deepEqual(fs.readFileSync(installed), payload);

    // Tamper with SHA256SUMS.txt and verify fail-closed behavior
    const badSums = sumsLines.map((l) => l.replace(digest, '0'.repeat(64))).join('\n') + '\n';
    fs.writeFileSync(path.join(releaseDir, 'SHA256SUMS.txt'), badSums, 'utf8');

    const badRes = spawnSync('sh', [path.join(REPO_ROOT, 'scripts', 'install.sh')], {
      env: { ...env, BLINK_INSTALL_DIR: installDirBad },
      encoding: 'utf8',
    });
    assert.notEqual(badRes.status, 0);
    assert.match(badRes.stderr, /SHA-256 checksum mismatch/);
    assert.ok(!fs.existsSync(path.join(installDirBad, 'blink')));
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});
