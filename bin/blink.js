#!/usr/bin/env node
const { launchNative } = require('../scripts/launch-native');
const { resolveBinary, isSupported } = require('../scripts/resolve-binary');

function main() {
  const bin = resolveBinary();
  if (!bin) {
    const where = `${process.platform}-${process.arch}`;
    console.error(
      isSupported()
        ? `blink: native binary missing for ${where}. Reinstall @clype/blink, or build from source with cargo build --release.`
        : `blink: no prebuilt binary for ${where}. Build from source with cargo build --release.`,
    );
    return 1;
  }

  return launchNative(bin, process.argv.slice(2));
}

// Setting exitCode lets Node flush launcher diagnostics on Windows.
process.exitCode = main();
