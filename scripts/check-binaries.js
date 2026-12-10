#!/usr/bin/env node
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { PLATFORMS, ROOT } from './resolve-binary.js';
import { assertStaticWindowsRuntime } from './check-windows-runtime.js';

const __filename = fileURLToPath(import.meta.url);

function binaryPath(root, platform) {
  return path.join(root, 'binaries', platform.dir, platform.exec);
}

export function validateBinaries(root = ROOT) {
  const missing = PLATFORMS.filter(
    (platform) => !fs.existsSync(binaryPath(root, platform)),
  );
  if (missing.length) {
    throw new Error(
      'missing native binaries:\n' +
        missing
          .map((platform) => `  binaries/${platform.dir}/${platform.exec}`)
          .join('\n'),
    );
  }

  const windows = PLATFORMS.find(
    (platform) => platform.platform === 'win32' && platform.arch === 'x64',
  );
  if (!windows) {
    throw new Error('no win32/x64 entry found in supported platforms');
  }
  assertStaticWindowsRuntime(binaryPath(root, windows));
}

function isMain() {
  if (!process.argv[1]) return false;
  const argvPath = path.resolve(process.argv[1]);
  try {
    return fs.realpathSync(argvPath) === fs.realpathSync(__filename);
  } catch {
    return argvPath === __filename;
  }
}

if (isMain()) {
  try {
    validateBinaries();
    console.log(
      `prepublishOnly: all ${PLATFORMS.length} native binaries are present and self-contained.`,
    );
  } catch (error) {
    console.error(
      `prepublishOnly: refusing to publish — ${error.message}\n` +
        '  Binaries are assembled in CI before publish; do not publish locally.',
    );
    process.exitCode = 1;
  }
}
