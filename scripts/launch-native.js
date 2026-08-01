const { spawnSync } = require('node:child_process');

function launchNative(binary, args, options = {}) {
  const spawn = options.spawnSync || spawnSync;
  const reportError = options.reportError || console.error;
  const result = spawn(binary, args, { stdio: 'inherit' });

  if (result.error) {
    reportError(`blink: failed to start native binary: ${result.error.message}`);
    return 1;
  }

  if (result.signal) {
    reportError(`blink: native binary terminated by ${result.signal}`);
    return 1;
  }

  if (typeof result.status !== 'number') {
    reportError('blink: native binary exited without a status code');
    return 1;
  }

  return result.status;
}

module.exports = { launchNative };
