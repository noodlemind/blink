#!/usr/bin/env node
const fs = require('node:fs');
const path = require('node:path');
const { PLATFORMS, ROOT } = require('./resolve-binary');

const missing = PLATFORMS.filter(
  (p) => !fs.existsSync(path.join(ROOT, 'binaries', p.dir, p.exec)),
);

if (missing.length) {
  console.error(
    'prepublishOnly: refusing to publish — missing native binaries:\n' +
      missing.map((p) => `  binaries/${p.dir}/${p.exec}`).join('\n') +
      '\n  Binaries are assembled in CI before publish; do not publish locally.',
  );
  process.exit(1);
}

console.log(`prepublishOnly: all ${PLATFORMS.length} native binaries present.`);
