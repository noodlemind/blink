import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const PACKAGE_ROOT = path.join(__dirname, '..');

export function isNodeModulesInstall(packageRoot) {
  return packageRoot.split(path.sep).includes('node_modules');
}

export function shimCandidates({ env = {}, scriptDir = __dirname, execPath } = {}) {
  const candidates = [];
  if (env.npm_config_prefix) {
    candidates.push(path.join(env.npm_config_prefix, 'bin', 'blink'));
  }
  candidates.push(path.resolve(scriptDir, '../../../.bin/blink'));
  if (execPath) {
    candidates.push(path.resolve(execPath, '../blink'));
  }
  return [...new Set(candidates)];
}

function packageBin(packageRoot) {
  return path.resolve(packageRoot, 'bin', 'blink.js');
}

export function nativeBinary(packageRoot, platform, arch) {
  return path.join(packageRoot, 'binaries', `${platform}-${arch}`, 'blink');
}

function samePath(left, right) {
  return path.resolve(left) === path.resolve(right);
}

export function pointsToPackageBin(fsImpl, shim, packageRoot) {
  const expected = packageBin(packageRoot);
  if (samePath(shim, expected)) return false;
  let stat;
  try {
    stat = fsImpl.lstatSync(shim);
  } catch {
    return false;
  }
  if (!stat.isSymbolicLink() && !stat.isFile()) return false;
  try {
    const resolved = fsImpl.realpathSync(shim);
    let expectedReal = expected;
    try {
      expectedReal = fsImpl.realpathSync(expected);
    } catch {
      // The shim can still name blink.js when the mock has no real file.
    }
    return samePath(resolved, expectedReal);
  } catch {
    return false;
  }
}

function replaceShim(fsImpl, shim, binary) {
  const tmp = `${shim}.${process.pid}.blink-tmp`;
  fsImpl.symlinkSync(binary, tmp);
  try {
    fsImpl.renameSync(tmp, shim);
  } catch (err) {
    try {
      fsImpl.unlinkSync(tmp);
    } catch {
      // Best-effort cleanup of the temporary link.
    }
    throw err;
  }
}

export function linkNativeBin(options = {}) {
  try {
    const fsImpl = options.fs || fs;
    const platform = options.platform || process.platform;
    const arch = options.arch || process.arch;
    const packageRoot = options.packageRoot || PACKAGE_ROOT;
    const env = options.env || process.env;

    if (!isNodeModulesInstall(packageRoot)) {
      return { linked: false, reason: 'not-installed' };
    }
    if (platform === 'win32') {
      return { linked: false, reason: 'windows' };
    }

    const binary = nativeBinary(packageRoot, platform, arch);
    if (!fsImpl.existsSync(binary)) {
      return { linked: false, reason: 'missing-binary' };
    }

    const candidates = options.shimCandidates || shimCandidates({
      env,
      scriptDir: options.scriptDir || __dirname,
      execPath: options.execPath === undefined ? process.execPath : options.execPath,
    });

    let failed = false;
    for (const shim of candidates) {
      if (!pointsToPackageBin(fsImpl, shim, packageRoot)) continue;
      try {
        replaceShim(fsImpl, shim, binary);
        return { linked: true, shim, target: binary };
      } catch {
        failed = true;
      }
    }
    return { linked: false, reason: failed ? 'error' : 'no-shim' };
  } catch {
    return { linked: false, reason: 'error' };
  }
}

export function runPostinstall() {
  try {
    linkNativeBin();
  } catch {
    // npm install must succeed even when the symlink cannot be created.
  }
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
  runPostinstall();
}
