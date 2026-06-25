#!/usr/bin/env node
const { spawnSync } = require('node:child_process');

const { resolveBinary } = require('../scripts/resolve-binary');

const bin = resolveBinary();
if (!bin) {
  console.error(
    'blink: native binary not found.\n' +
      '  npm install: re-run `npm install -g @noodlemind/blink`\n' +
      '  from source: `cargo build --release` in the repo',
  );
  process.exit(1);
}

const result = spawnSync(bin, process.argv.slice(2), { stdio: 'inherit' });
process.exit(result.status ?? 1);
