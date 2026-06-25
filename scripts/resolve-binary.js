const fs = require('node:fs');
const path = require('node:path');

const { getPlatformAsset } = require('./platform');

const ROOT = path.join(__dirname, '..');

function resolveBinary() {
  const asset = getPlatformAsset();
  if (!asset) {
    return null;
  }

  const installed = path.join(ROOT, 'native', asset.execName);
  if (fs.existsSync(installed)) {
    return installed;
  }

  // Monorepo dev: use a local cargo build when present
  const localRelease = path.join(ROOT, 'target', 'release', asset.execName);
  if (fs.existsSync(localRelease)) {
    return localRelease;
  }

  const localDebug = path.join(ROOT, 'target', 'debug', asset.execName);
  if (fs.existsSync(localDebug)) {
    return localDebug;
  }

  return null;
}

module.exports = { resolveBinary, ROOT };
