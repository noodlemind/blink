#!/usr/bin/env node
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { PLATFORMS, resolveBinary } from './resolve-binary.js';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, '..');

function npmCmd() {
  return process.platform === 'win32' ? 'npm.cmd' : 'npm';
}

function runOrThrow(cmd, args, { cwd, env, label, shell = false }) {
  const res = spawnSync(cmd, args, {
    cwd,
    env,
    encoding: 'utf8',
    windowsHide: true,
    timeout: 60_000,
    shell,
  });
  if (res.error) {
    throw new Error(`${label || cmd}: ${res.error.message}`);
  }
  if (res.status !== 0) {
    throw new Error(
      `${label || cmd} failed (${res.status}):\n${res.stdout || ''}\n${res.stderr || ''}`,
    );
  }
  return res;
}

function hasAllReleaseBinaries(root) {
  return PLATFORMS.every((p) =>
    fs.existsSync(path.join(root, 'binaries', p.dir, p.exec)),
  );
}

function stageLocalPackage(stageDir, localBin) {
  for (const rel of ['package.json', 'README.md', 'LICENSE']) {
    fs.copyFileSync(path.join(REPO_ROOT, rel), path.join(stageDir, rel));
  }
  for (const dir of ['bin', 'sdk', 'scripts']) {
    fs.cpSync(path.join(REPO_ROOT, dir), path.join(stageDir, dir), {
      recursive: true,
    });
  }
  const destBinDir = path.join(
    stageDir,
    'binaries',
    `${process.platform}-${process.arch}`,
  );
  fs.mkdirSync(destBinDir, { recursive: true });
  const execName = process.platform === 'win32' ? 'blink.exe' : 'blink';
  const destBin = path.join(destBinDir, execName);
  fs.copyFileSync(localBin, destBin);
  if (process.platform !== 'win32') {
    fs.chmodSync(destBin, 0o755);
  }
}

async function main() {
  const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-pack-smoke-'));
  const npmCache = path.join(tmpRoot, 'npm-cache');
  fs.mkdirSync(npmCache, { recursive: true });
  const npmEnv = {
    ...process.env,
    npm_config_cache: npmCache,
    npm_config_update_notifier: 'false',
    npm_config_audit: 'false',
    npm_config_fund: 'false',
    npm_config_offline: 'true',
  };

  try {
    const releaseAssembled = hasAllReleaseBinaries(REPO_ROOT);
    let packDir = REPO_ROOT;
    const packArgs = ['pack', '--json', '--pack-destination', tmpRoot];

    if (!releaseAssembled) {
      const localBin = resolveBinary({ root: REPO_ROOT });
      assert.ok(
        localBin,
        'no compiled blink binary found (run cargo build --release first)',
      );
      packDir = path.join(tmpRoot, 'stage');
      fs.mkdirSync(packDir, { recursive: true });
      stageLocalPackage(packDir, localBin);
      packArgs.push('--ignore-scripts');
    }

    const packRes = runOrThrow(npmCmd(), packArgs, {
      cwd: packDir,
      env: npmEnv,
      label: 'npm pack',
      shell: process.platform === 'win32',
    });
    const packMeta = JSON.parse(packRes.stdout.trim());
    assert.ok(Array.isArray(packMeta) && packMeta.length === 1);
    const info = packMeta[0];
    const tarball = path.join(tmpRoot, info.filename);
    assert.ok(fs.existsSync(tarball), `missing tarball ${tarball}`);

    const pkgJson = JSON.parse(
      fs.readFileSync(path.join(REPO_ROOT, 'package.json'), 'utf8'),
    );
    assert.equal(pkgJson.scripts?.postinstall, undefined, 'package.json must not define a postinstall script');

    const packedPaths = new Set((info.files || []).map((f) => f.path));
    for (const required of [
      'package.json',
      'README.md',
      'LICENSE',
      'bin/blink.js',
      'sdk/index.js',
      'sdk/index.d.ts',
      'scripts/launch-native.js',
      'scripts/resolve-binary.js',
    ]) {
      assert.ok(packedPaths.has(required), `tarball missing required file: ${required}`);
    }
    if (releaseAssembled) {
      for (const p of PLATFORMS) {
        const relBin = `binaries/${p.dir}/${p.exec}`;
        assert.ok(packedPaths.has(relBin), `release tarball missing platform binary: ${relBin}`);
      }
    } else {
      const hostExec = process.platform === 'win32' ? 'blink.exe' : 'blink';
      const hostBin = `binaries/${process.platform}-${process.arch}/${hostExec}`;
      assert.ok(packedPaths.has(hostBin), `tarball missing host platform binary: ${hostBin}`);
    }
    assert.ok(
      !packedPaths.has('scripts/link-native.js'),
      'tarball must not include removed scripts/link-native.js',
    );
    for (const packed of packedPaths) {
      assert.ok(
        !/^(?:lib|target|crates|test|docs|\.git)\//.test(packed),
        `tarball must not include non-package path: ${packed}`,
      );
    }

    for (const ignoreScripts of [true, false]) {
      const mode = ignoreScripts ? 'ignore-scripts' : 'default';
      const prefix = path.join(tmpRoot, `install-${mode}`);
      const home = path.join(tmpRoot, `home-${mode}`);
      const cache = path.join(tmpRoot, `cache-${mode}`);
      fs.mkdirSync(prefix, { recursive: true });
      fs.mkdirSync(home, { recursive: true });
      fs.mkdirSync(cache, { recursive: true });

      const installArgs = ['install', '--prefix', prefix, '--no-save'];
      if (ignoreScripts) {
        installArgs.push('--ignore-scripts');
      }
      installArgs.push(tarball);

      runOrThrow(npmCmd(), installArgs, {
        cwd: prefix,
        env: npmEnv,
        label: `npm install (${mode})`,
        shell: process.platform === 'win32',
      });

      const shimName = process.platform === 'win32' ? 'blink.cmd' : 'blink';
      const binShim = path.join(prefix, 'node_modules', '.bin', shimName);
      assert.ok(fs.existsSync(binShim), `npm install (${mode}) missing .bin shim: ${binShim}`);

      const binLauncher = path.join(prefix, 'node_modules', '@clype', 'blink', 'bin', 'blink.js');
      const cliEnv = {
        ...process.env,
        BLINK_HOME: home,
        BLINK_CACHE_DIR: cache,
      };
      delete cliEnv.BLINK_NOTEBOOK;

      const verRes = runOrThrow(process.execPath, [binLauncher, '--version'], {
        cwd: prefix,
        env: cliEnv,
        label: `CLI --version (${mode})`,
      });
      assert.match(verRes.stdout.trim(), /^blink \d+\.\d+\.\d+$/);

      runOrThrow(process.execPath, [binLauncher, '++', `pack smoke note ${mode}`], {
        cwd: prefix,
        env: cliEnv,
        label: `CLI capture (${mode})`,
      });

      // Smoke test real ESM import('@clype/blink') from the installed package prefix
      const consumerScript = `
        import assert from 'node:assert/strict';
        import { createClient, resolveBinary } from '@clype/blink';
        const bin = resolveBinary();
        assert.ok(bin, 'resolveBinary returned null in installed package');
        const client = createClient({
          home: ${JSON.stringify(home)},
          cacheDir: ${JSON.stringify(cache)},
          notebook: 'project/pack',
        });
        const v = await client.version();
        assert.match(v, /^blink \\d+\\.\\d+\\.\\d+$/);
        const put = await client.doc.put('notes/smoke.md', '---\\nid: pack/smoke\\ntitle: Pack Smoke\\nkind: note\\nstatus: active\\n---\\n\\nHello pack.\\n', { expectRev: 'none' });
        assert.equal(put.ok, true);
        const got = await client.doc.get('pack/smoke');
        assert.equal(got.data.title, 'Pack Smoke');
        const doc = await client.doctor({ verify: true });
        assert.equal(doc.verification.ok, true);
      `;
      runOrThrow(process.execPath, ['--input-type=module', '--eval', consumerScript], {
        cwd: prefix,
        env: cliEnv,
        label: `ESM SDK import (${mode})`,
      });
    }

    console.log(
      `pack smoke passed (${info.filename}, ${packedPaths.size} files, mode=${releaseAssembled ? 'release-4-platforms' : 'local-host'})`,
    );
  } finally {
    fs.rmSync(tmpRoot, { recursive: true, force: true });
  }
}

await main();
