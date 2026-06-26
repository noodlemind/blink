#!/usr/bin/env node
/* eslint-disable no-console */
const fs = require('node:fs');
const https = require('node:https');
const path = require('node:path');

const { getPlatformAsset } = require('./platform');
const { ROOT } = require('./resolve-binary');

const REPO = process.env.BLINK_DOWNLOAD_REPO || 'noodlemind/blink';
const SKIP = process.env.BLINK_SKIP_NATIVE_DOWNLOAD === '1';

function readVersion() {
  const pkg = JSON.parse(
    fs.readFileSync(path.join(ROOT, 'package.json'), 'utf8'),
  );
  return pkg.version;
}

function download(url) {
  return new Promise((resolve, reject) => {
    https
      .get(url, (res) => {
        if (
          res.statusCode &&
          res.statusCode >= 300 &&
          res.statusCode < 400 &&
          res.headers.location
        ) {
          download(res.headers.location).then(resolve, reject);
          return;
        }
        if (res.statusCode !== 200) {
          reject(new Error(`HTTP ${res.statusCode} for ${url}`));
          res.resume();
          return;
        }
        const chunks = [];
        res.on('data', (chunk) => chunks.push(chunk));
        res.on('end', () => resolve(Buffer.concat(chunks)));
      })
      .on('error', reject);
  });
}

async function main() {
  if (SKIP) {
    console.log('blink: skipped native download (BLINK_SKIP_NATIVE_DOWNLOAD=1)');
    return;
  }

  const asset = getPlatformAsset();
  if (!asset) {
    console.warn(
      `blink: no prebuilt binary for ${process.platform}-${process.arch}. ` +
        'Build from source: https://github.com/noodlemind/blink',
    );
    return;
  }

  const version = readVersion();
  const nativeDir = path.join(ROOT, 'native');
  const dest = path.join(nativeDir, asset.execName);

  if (fs.existsSync(dest)) {
    return;
  }

  const localRelease = path.join(ROOT, 'target', 'release', asset.execName);
  if (fs.existsSync(localRelease)) {
    console.log('blink: using local cargo build');
    return;
  }

  fs.mkdirSync(nativeDir, { recursive: true });
  const url =
    `https://github.com/${REPO}/releases/download/v${version}/${asset.artifact}`;

  console.log(`blink: downloading ${asset.artifact} (v${version})…`);
  try {
    const data = await download(url);
    fs.writeFileSync(dest, data);
    if (process.platform !== 'win32') {
      fs.chmodSync(dest, 0o755);
    }
    console.log('blink: native binary installed');
  } catch (err) {
    if (fs.existsSync(dest)) {
      fs.unlinkSync(dest);
    }
    console.warn(
      `blink: could not download native binary (${err.message}).\n` +
        `  If v${version} is not released yet, build locally:\n` +
        '    cargo build --release\n' +
        '  Or set BLINK_SKIP_NATIVE_DOWNLOAD=1 when installing from a git checkout.',
    );
  }
}

main();
