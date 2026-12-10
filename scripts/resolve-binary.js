import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
export const ROOT = path.join(__dirname, '..');

export const PLATFORMS = [
  { platform: 'darwin', arch: 'arm64', dir: 'darwin-arm64', exec: 'blink' },
  { platform: 'darwin', arch: 'x64', dir: 'darwin-x64', exec: 'blink' },
  { platform: 'linux', arch: 'x64', dir: 'linux-x64', exec: 'blink' },
  { platform: 'win32', arch: 'x64', dir: 'win32-x64', exec: 'blink.exe' },
];

export function execName(platform) {
  return platform === 'win32' ? 'blink.exe' : 'blink';
}

export function candidatePaths(platform, arch, root) {
  const exec = execName(platform);
  return [
    path.join(root, 'binaries', `${platform}-${arch}`, exec),
    path.join(root, 'target', 'release', exec),
    path.join(root, 'target', 'debug', exec),
  ];
}

export function resolveBinary(opts = {}) {
  const platform = opts.platform || process.platform;
  const arch = opts.arch || process.arch;
  const root = opts.root || ROOT;
  for (const candidate of candidatePaths(platform, arch, root)) {
    if (fs.existsSync(candidate)) {
      return candidate;
    }
  }
  return null;
}

export function isSupported(platform = process.platform, arch = process.arch) {
  return PLATFORMS.some((p) => p.platform === platform && p.arch === arch);
}
