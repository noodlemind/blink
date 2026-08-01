#!/usr/bin/env node
const fs = require('node:fs');
const path = require('node:path');
const { PLATFORMS, ROOT } = require('./resolve-binary');
const {
  assertStaticWindowsRuntime,
} = require('./check-windows-runtime');

function binaryPath(root, platform) {
  return path.join(root, 'binaries', platform.dir, platform.exec);
}

function validateBinaries(root = ROOT) {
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

if (require.main === module) {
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

module.exports = { validateBinaries };
