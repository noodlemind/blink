#!/usr/bin/env node
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);

const SHA256_RE = /^[0-9a-f]{64}$/;
const SEMVER_RE = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/;
const HOMEPAGE_RE = /^https:\/\/[^\s"'`\\#]+$/;
const RELEASE_REPO_RE = /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/;

function assertValidSha256(value, label) {
  const normalized = typeof value === 'string' ? value.trim().toLowerCase() : '';
  if (!SHA256_RE.test(normalized)) {
    throw new Error(`invalid SHA-256 for ${label}: expected 64 hex chars, got ${JSON.stringify(value)}`);
  }
  return normalized;
}

export function parseSha256Sums(text) {
  const map = new Map();
  for (const rawLine of text.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line) continue;
    const match = line.match(/^([0-9a-fA-F]{64})\s+[*./]*(.+)$/);
    if (!match) continue;
    map.set(match[2].trim(), match[1].toLowerCase());
  }
  return map;
}

export function renderHomebrewFormula({
  version,
  releaseRepo = 'noodlemind/blink',
  homepage = 'https://github.com/noodlemind/blink',
  sha256MacosArm64,
  sha256MacosX64,
  sha256LinuxX64,
}) {
  const cleanVersion = typeof version === 'string' ? version.trim().replace(/^v/, '') : '';
  if (!SEMVER_RE.test(cleanVersion)) {
    throw new Error(`invalid semver version: ${JSON.stringify(version)}`);
  }
  if (typeof releaseRepo !== 'string' || !RELEASE_REPO_RE.test(releaseRepo)) {
    throw new Error(`invalid releaseRepo: ${JSON.stringify(releaseRepo)}`);
  }
  if (typeof homepage !== 'string' || !HOMEPAGE_RE.test(homepage)) {
    throw new Error(`invalid homepage URL: ${JSON.stringify(homepage)}`);
  }

  const armSha = assertValidSha256(sha256MacosArm64, 'macos-arm64');
  const macIntelSha = assertValidSha256(sha256MacosX64, 'macos-x86_64');
  const linuxSha = assertValidSha256(sha256LinuxX64, 'linux-x86_64');
  const base = `https://github.com/${releaseRepo}/releases/download/v${cleanVersion}`;

  return `class Blink < Formula
  desc "Local-first plain-text outliner, notebook, and structured Markdown CLI"
  homepage "${homepage}"
  license "MIT"

  on_macos do
    on_arm do
      url "${base}/blink-macos-arm64"
      sha256 "${armSha}"
    end

    on_intel do
      url "${base}/blink-macos-x86_64"
      sha256 "${macIntelSha}"
    end
  end

  on_linux do
    on_intel do
      url "${base}/blink-linux-x86_64"
      sha256 "${linuxSha}"
    end
  end

  def install
    asset = if OS.mac? && Hardware::CPU.arm?
      "blink-macos-arm64"
    elsif OS.mac?
      "blink-macos-x86_64"
    else
      "blink-linux-x86_64"
    end
    bin.install asset => "blink"
  end

  test do
    ENV["BLINK_HOME"] = testpath/"blink-home"
    ENV["BLINK_CACHE_DIR"] = testpath/"blink-cache"
    assert_match "blink #{version}", shell_output("#{bin}/blink --version")
    shell_output("#{bin}/blink ++ \\"homebrew test note\\"")
    assert_match "homebrew test note", shell_output("#{bin}/blink search homebrew")
  end
end
`;
}

function parseCliArgs(argv) {
  const opts = {};
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (!arg.startsWith('--')) {
      throw new Error(`unexpected positional argument: ${arg}`);
    }
    const key = arg.slice(2);
    const next = argv[i + 1];
    if (next === undefined || next.startsWith('--')) {
      throw new Error(`missing value for --${key}`);
    }
    opts[key] = next;
    i += 1;
  }
  return opts;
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
  const opts = parseCliArgs(process.argv.slice(2));
  let shaMacosArm64 = opts['macos-arm64'];
  let shaMacosX64 = opts['macos-x64'];
  let shaLinuxX64 = opts['linux-x64'];

  if (opts.sums) {
    const sums = parseSha256Sums(fs.readFileSync(opts.sums, 'utf8'));
    shaMacosArm64 = shaMacosArm64 || sums.get('blink-macos-arm64');
    shaMacosX64 = shaMacosX64 || sums.get('blink-macos-x86_64');
    shaLinuxX64 = shaLinuxX64 || sums.get('blink-linux-x86_64');
  }

  const rendered = renderHomebrewFormula({
    version: opts.version,
    releaseRepo: opts['release-repo'],
    homepage: opts.homepage,
    sha256MacosArm64: shaMacosArm64,
    sha256MacosX64: shaMacosX64,
    sha256LinuxX64: shaLinuxX64,
  });

  if (opts.out) {
    fs.mkdirSync(path.dirname(path.resolve(opts.out)), { recursive: true });
    fs.writeFileSync(opts.out, rendered, 'utf8');
  } else {
    process.stdout.write(rendered);
  }
}
