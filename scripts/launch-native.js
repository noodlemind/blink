import { spawnSync } from 'node:child_process';
import os from 'node:os';

export function launchNative(binary, args, options = {}) {
  const spawn = options.spawnSync || spawnSync;
  const reportError = options.reportError || console.error;
  const ignoreSigint = () => {};

  process.on('SIGINT', ignoreSigint);
  let result;
  try {
    result = spawn(binary, args, { stdio: 'inherit' });
  } finally {
    process.removeListener('SIGINT', ignoreSigint);
  }

  if (result.error) {
    reportError(`blink: failed to start native binary: ${result.error.message}`);
    return 1;
  }

  if (result.signal) {
    const sigNum = os.constants.signals[result.signal];
    return typeof sigNum === 'number' ? 128 + sigNum : 1;
  }

  if (typeof result.status !== 'number') {
    reportError('blink: native binary exited without a status code');
    return 1;
  }

  return result.status;
}
