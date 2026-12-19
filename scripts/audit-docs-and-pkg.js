#!/usr/bin/env node
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);

export const BANNED_LEGACY_DOC_TERMS = [
  { pattern: /\b(?:oclif|better-sqlite3)\b/i, label: 'legacy Node dependency reference' },
  { pattern: /\bnpm-first-publish\.yml\b/, label: 'deleted workflow reference (npm-first-publish.yml)' },
  { pattern: /\bindex\.queue\b/, label: 'obsolete index.queue reference' },
];

function listMarkdownFiles(dirPath) {
  const out = [];
  if (!fs.existsSync(dirPath)) {
    return out;
  }
  for (const entry of fs.readdirSync(dirPath, { withFileTypes: true })) {
    const full = path.join(dirPath, entry.name);
    if (entry.isDirectory()) {
      out.push(...listMarkdownFiles(full));
    } else if (entry.isFile() && entry.name.endsWith('.md')) {
      out.push(full);
    }
  }
  return out.sort();
}

function escapeRegExp(str) {
  return str.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

export function readActualSchemaVersion(repoRoot) {
  const storePath = path.join(repoRoot, 'crates/blink-index-sqlite/src/store.rs');
  if (!fs.existsSync(storePath)) {
    return null;
  }
  const text = fs.readFileSync(storePath, 'utf8');
  const match = text.match(/pub\s+const\s+SCHEMA_VERSION\s*:\s*i32\s*=\s*(\d+)\s*;/);
  return match ? Number.parseInt(match[1], 10) : null;
}

export function extractBacktickedRepoPaths(markdownText) {
  const found = new Set();
  const re = /`([^`\n]+)`/g;
  let m;
  while ((m = re.exec(markdownText)) !== null) {
    const token = m[1].trim();
    if (
      /^(?:crates|blink|scripts|bin|docs|sdk|test|platform|\.github|\.agents)\/[A-Za-z0-9._/-]+$/.test(
        token,
      ) &&
      !token.endsWith('/')
    ) {
      found.add(token);
    }
  }
  return Array.from(found);
}

export function extractSlashCommands(composerSource, constName = 'SLASH_COMMANDS') {
  const blockRe = new RegExp(
    `pub\\s+const\\s+${escapeRegExp(constName)}\\s*:\\s*&\\[SlashSpec\\]\\s*=\\s*&\\[([\\s\\S]*?)\\];`,
  );
  const blockMatch = composerSource.match(blockRe);
  if (!blockMatch) {
    return [];
  }
  const cmds = [];
  const nameRe = /name:\s*"(\/[a-z-]+)"/g;
  let m;
  while ((m = nameRe.exec(blockMatch[1])) !== null) {
    cmds.push(m[1]);
  }
  return cmds;
}

export function extractCliCommands(routeSource) {
  const blockMatch = routeSource.match(
    /const\s+COMMANDS\s*:\s*&\[&str\]\s*=\s*&\[([\s\S]*?)\];/,
  );
  if (!blockMatch) {
    return [];
  }
  const cmds = [];
  const nameRe = /"([a-z0-9_-]+)"/g;
  let m;
  while ((m = nameRe.exec(blockMatch[1])) !== null) {
    cmds.push(m[1]);
  }
  return cmds;
}

export function auditReadme(repoRoot) {
  const violations = [];
  const readmePath = path.join(repoRoot, 'README.md');
  if (!fs.existsSync(readmePath)) {
    violations.push('Missing README.md');
    return violations;
  }
  const text = fs.readFileSync(readmePath, 'utf8');
  if (/\]\((?:\.\/)?docs\//.test(text)) {
    violations.push('README.md must not contain relative links to docs/ (broken on npmjs.com)');
  }
  const relLinkRe = /!?\[[^\]]*\]\(([^)#\s]+)(?:#[^)]*)?\)/g;
  let m;
  while ((m = relLinkRe.exec(text)) !== null) {
    const target = m[1].trim();
    if (/^[a-z]+:/i.test(target)) {
      continue;
    }
    const resolved = path.resolve(repoRoot, target);
    if (!fs.existsSync(resolved)) {
      violations.push(`README.md has broken relative link target: ${target}`);
    }
  }
  return violations;
}

export function auditDocs(repoRoot) {
  const violations = [];
  const docsDir = path.join(repoRoot, 'docs');
  const actualSchema = readActualSchemaVersion(repoRoot);
  const files = listMarkdownFiles(docsDir);
  if (files.length === 0) {
    violations.push('No markdown files found under docs/');
    return violations;
  }
  for (const file of files) {
    const rel = path.relative(repoRoot, file).split(path.sep).join('/');
    const text = fs.readFileSync(file, 'utf8');
    for (const check of BANNED_LEGACY_DOC_TERMS) {
      if (check.pattern.test(text)) {
        violations.push(`${rel} contains stale term: ${check.label}`);
      }
    }
    if (actualSchema !== null) {
      const schemaRe = /SCHEMA_VERSION\s*=\s*(\d+)/g;
      let sm;
      while ((sm = schemaRe.exec(text)) !== null) {
        const docSchema = Number.parseInt(sm[1], 10);
        if (docSchema !== actualSchema) {
          violations.push(
            `${rel} states SCHEMA_VERSION = ${docSchema}, expected ${actualSchema}`,
          );
        }
      }
    }
    for (const refPath of extractBacktickedRepoPaths(text)) {
      if (!fs.existsSync(path.join(repoRoot, refPath))) {
        violations.push(`${rel} references missing repo path \`${refPath}\``);
      }
    }
  }
  return violations;
}

export function auditVersionParity(repoRoot) {
  const violations = [];
  const pkgPath = path.join(repoRoot, 'package.json');
  const wsCargoPath = path.join(repoRoot, 'Cargo.toml');
  const binCargoPath = path.join(repoRoot, 'blink/Cargo.toml');
  const manifestPath = path.join(repoRoot, '.release-please-manifest.json');

  if (
    !fs.existsSync(pkgPath) ||
    !fs.existsSync(wsCargoPath) ||
    !fs.existsSync(binCargoPath) ||
    !fs.existsSync(manifestPath)
  ) {
    violations.push(
      'Missing package.json, Cargo.toml, blink/Cargo.toml, or .release-please-manifest.json for version parity',
    );
    return violations;
  }

  let pkgVersion = null;
  try {
    pkgVersion = JSON.parse(fs.readFileSync(pkgPath, 'utf8')).version;
  } catch (err) {
    violations.push(`Invalid package.json JSON: ${err.message}`);
    return violations;
  }

  let manifestVersion = null;
  try {
    manifestVersion = JSON.parse(fs.readFileSync(manifestPath, 'utf8'))['.'];
  } catch (err) {
    violations.push(`Invalid .release-please-manifest.json JSON: ${err.message}`);
    return violations;
  }

  const wsCargo = fs.readFileSync(wsCargoPath, 'utf8');
  const wsSection = wsCargo.match(/\[workspace\.package\]([\s\S]*?)(?:\n\[|$)/);
  const wsVerMatch = wsSection?.[1].match(/^\s*version\s*=\s*"([^"]+)"/m);
  const wsVersion = wsVerMatch ? wsVerMatch[1] : null;

  const binCargo = fs.readFileSync(binCargoPath, 'utf8');
  const binSection = binCargo.match(/\[package\]([\s\S]*?)(?:\n\[|$)/);
  const binWorkspace = binSection?.[1].match(/^\s*version\.workspace\s*=\s*true/m);
  const binVerMatch = binSection?.[1].match(/^\s*version\s*=\s*"([^"]+)"/m);
  const binVersion = binWorkspace ? wsVersion : (binVerMatch ? binVerMatch[1] : null);

  if (!pkgVersion || !wsVersion || !binVersion || !manifestVersion) {
    violations.push(
      'Could not extract version from package.json, Cargo.toml, blink/Cargo.toml, or .release-please-manifest.json',
    );
    return violations;
  }
  if (
    pkgVersion !== wsVersion ||
    pkgVersion !== binVersion ||
    pkgVersion !== manifestVersion
  ) {
    violations.push(
      `Version mismatch: package.json=${pkgVersion}, workspace=${wsVersion}, blink/Cargo.toml=${binVersion}, .release-please-manifest.json=${manifestVersion}`,
    );
  }
  return violations;
}

const REQUIRED_FEATURE_SECTIONS = [
  '## Sub-features',
  '## Owning files',
  '## Driving it',
  '## Gotchas',
];

function hasSlashCommand(text, cmd) {
  return new RegExp(`(?<![A-Za-z0-9_/-])${escapeRegExp(cmd)}(?![A-Za-z0-9_-])`).test(text);
}

function hasCliCommand(text, cmd) {
  return new RegExp(`\\b${escapeRegExp(cmd)}\\b`).test(text);
}

export function auditFeatureMap(repoRoot) {
  const violations = [];
  const skillPath = path.join(repoRoot, '.agents/skills/blink-audit/SKILL.md');
  const featuresDir = path.join(repoRoot, '.agents/skills/blink-audit/features');
  const indexPath = path.join(featuresDir, 'README.md');
  if (!fs.existsSync(skillPath)) {
    violations.push('Missing .agents/skills/blink-audit/SKILL.md');
  }
  if (!fs.existsSync(indexPath)) {
    violations.push('Missing .agents/skills/blink-audit/features/README.md');
    return violations;
  }

  const featureFiles = listMarkdownFiles(featuresDir);
  let combinedText = '';
  for (const file of featureFiles) {
    const rel = path.relative(repoRoot, file).split(path.sep).join('/');
    const text = fs.readFileSync(file, 'utf8');
    combinedText += `\n${text}`;
    if (path.basename(file) !== 'README.md') {
      for (const heading of REQUIRED_FEATURE_SECTIONS) {
        if (!text.includes(heading)) {
          violations.push(`${rel} is missing required section "${heading}"`);
        }
      }
    }
    for (const refPath of extractBacktickedRepoPaths(text)) {
      if (!fs.existsSync(path.join(repoRoot, refPath))) {
        violations.push(`${rel} references missing repo path \`${refPath}\``);
      }
    }
  }

  const composerPath = path.join(repoRoot, 'blink/src/cli/composer.rs');
  if (fs.existsSync(composerPath)) {
    const composerSrc = fs.readFileSync(composerPath, 'utf8');
    for (const cmd of extractSlashCommands(composerSrc, 'SLASH_COMMANDS')) {
      if (!hasSlashCommand(combinedText, cmd)) {
        violations.push(`.agents/skills/blink-audit/features/ is missing SLASH_COMMANDS entry \`${cmd}\``);
      }
    }
    for (const cmd of extractSlashCommands(composerSrc, 'MEET_SLASH_COMMANDS')) {
      if (!hasSlashCommand(combinedText, cmd)) {
        violations.push(`.agents/skills/blink-audit/features/ is missing MEET_SLASH_COMMANDS entry \`${cmd}\``);
      }
    }
  }

  const routePath = path.join(repoRoot, 'blink/src/cli/route.rs');
  if (fs.existsSync(routePath)) {
    const routeSrc = fs.readFileSync(routePath, 'utf8');
    for (const cmd of extractCliCommands(routeSrc)) {
      if (!hasCliCommand(combinedText, cmd)) {
        violations.push(`.agents/skills/blink-audit/features/ is missing CLI COMMANDS entry \`${cmd}\``);
      }
    }
  }

  return violations;
}

export function runDocsAndPkgAudit(repoRoot = path.resolve(__dirname, '..')) {
  const violations = [
    ...auditReadme(repoRoot),
    ...auditDocs(repoRoot),
    ...auditVersionParity(repoRoot),
    ...auditFeatureMap(repoRoot),
  ];
  if (violations.length > 0) {
    throw new Error(`Docs & packaging audit failed:\n- ${violations.join('\n- ')}`);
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
  try {
    runDocsAndPkgAudit();
    console.log('Docs, packaging, and feature-map audit passed.');
  } catch (err) {
    console.error(err.message);
    process.exit(1);
  }
}
