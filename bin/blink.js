#!/usr/bin/env node
const { spawnSync } = require('node:child_process');

const { resolveBinary, isSupported } = require('../scripts/resolve-binary');

const bin = resolveBinary();
if (!bin) {
  const where = `${process.platform}-${process.arch}`;
  console.error(
    isSupported()
      ? `blink: native binary missing for ${where}. Reinstall @clype/blink, or build from source with cargo build --release.`
      : `blink: no prebuilt binary for ${where}. Build from source with cargo build --release.`,
  );
  process.exit(1);
}

const result = spawnSync(bin, process.argv.slice(2), { stdio: 'inherit' });
process.exit(result.status ?? 1);
