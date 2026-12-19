#!/usr/bin/env node
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);

export const REQUIRED_FACTORY_FILES = [
  'rust-toolchain.toml',
  'clippy.toml',
  'deny.toml',
];

export const MEMBER_MANIFESTS = {
  'blink-core': 'crates/blink-core/Cargo.toml',
  'blink-index-sqlite': 'crates/blink-index-sqlite/Cargo.toml',
  'blink-mcp': 'crates/blink-mcp/Cargo.toml',
  blink: 'blink/Cargo.toml',
};

export const FORBIDDEN_DEPS = {
  'blink-core': ['rusqlite', 'blink-index-sqlite', 'serde', 'serde_json', 'blink', 'blink-mcp'],
  'blink-index-sqlite': ['blink', 'blink-mcp'],
  'blink-mcp': ['rusqlite'],
};

export const SOURCE_RULES = [
  {
    dir: 'blink/src/cli',
    forbidden: [
      { pattern: /\bblink_index_sqlite\b/, label: 'blink_index_sqlite' },
      { pattern: /\brusqlite\b/, label: 'rusqlite' },
    ],
    reason: 'CLI modules must talk to Blink facade, never directly to SQLite index',
  },
  {
    dir: 'blink/src/web',
    forbidden: [
      { pattern: /\bblink_index_sqlite\b/, label: 'blink_index_sqlite' },
      { pattern: /\brusqlite\b/, label: 'rusqlite' },
    ],
    reason: 'Web modules must talk to Blink facade, never directly to SQLite index',
  },
  {
    dir: 'crates/blink-core/src',
    forbidden: [
      { pattern: /\brusqlite\b/, label: 'rusqlite' },
      { pattern: /\bserde_json\b/, label: 'serde_json' },
    ],
    reason: 'blink-core must remain storage/format agnostic',
  },
  {
    dir: 'crates',
    forbidden: [{ pattern: /_keep_imports_used/, label: '_keep_imports_used' }],
    reason: 'Do not keep dead-code import hacks',
  },
  {
    dir: 'blink/src',
    forbidden: [{ pattern: /_keep_imports_used/, label: '_keep_imports_used' }],
    reason: 'Do not keep dead-code import hacks',
  },
];

function listRustFiles(dirPath) {
  const out = [];
  if (!fs.existsSync(dirPath)) {
    return out;
  }
  const entries = fs.readdirSync(dirPath, { withFileTypes: true });
  for (const entry of entries) {
    const full = path.join(dirPath, entry.name);
    if (entry.isDirectory()) {
      out.push(...listRustFiles(full));
    } else if (entry.isFile() && entry.name.endsWith('.rs')) {
      out.push(full);
    }
  }
  return out.sort();
}

export function parseCargoTomlDeps(tomlText) {
  const depPackages = new Map();
  let sectionMode = 'none';
  let subtableAlias = null;

  for (const rawLine of tomlText.split(/\r?\n/)) {
    const line = rawLine.replace(/#.*$/, '').trim();
    if (!line) continue;

    if (/^\[\[/.test(line)) {
      sectionMode = 'none';
      subtableAlias = null;
      continue;
    }

    const section = line.match(/^\[(.+)\]$/);
    if (section) {
      const name = section[1].trim();
      const subtableMatch = name.match(
        /^(?:.+\.)?(?:dev-|build-)?dependencies\.([A-Za-z0-9_-]+)$/,
      );
      if (subtableMatch) {
        sectionMode = 'subtable';
        subtableAlias = subtableMatch[1];
        if (!depPackages.has(subtableAlias)) {
          depPackages.set(subtableAlias, null);
        }
      } else if (/^(?:.+\.)?(?:dev-|build-)?dependencies$/.test(name)) {
        sectionMode = 'table';
        subtableAlias = null;
      } else {
        sectionMode = 'none';
        subtableAlias = null;
      }
      continue;
    }

    if (sectionMode === 'subtable' && subtableAlias) {
      const pkgMatch = line.match(/^package\s*=\s*["']([^"']+)["']/);
      if (pkgMatch) {
        depPackages.set(subtableAlias, pkgMatch[1]);
      }
      continue;
    }

    if (sectionMode !== 'table') continue;
    const keyMatch = line.match(/^([A-Za-z0-9_-]+)(?:\.([A-Za-z0-9_.-]+))?\s*=\s*(.+)$/);
    if (!keyMatch) continue;
    const alias = keyMatch[1];
    const subKey = keyMatch[2] || null;
    const rhs = keyMatch[3];
    if (!depPackages.has(alias)) {
      depPackages.set(alias, null);
    }
    if (subKey === 'package') {
      const pkgMatch = rhs.match(/^["']([^"']+)["']/);
      if (pkgMatch) {
        depPackages.set(alias, pkgMatch[1]);
      }
    } else if (!subKey) {
      const pkgMatch = rhs.match(/\bpackage\s*=\s*["']([^"']+)["']/);
      if (pkgMatch) {
        depPackages.set(alias, pkgMatch[1]);
      }
    }
  }

  return Array.from(depPackages.entries()).map(([alias, pkg]) => pkg || alias);
}

export function loadWorkspaceDepsFromManifests(repoRoot) {
  const packages = [];
  for (const [pkgName, relPath] of Object.entries(MEMBER_MANIFESTS)) {
    const abs = path.join(repoRoot, relPath);
    if (!fs.existsSync(abs)) {
      continue;
    }
    const deps = parseCargoTomlDeps(fs.readFileSync(abs, 'utf8'));
    packages.push({
      name: pkgName,
      dependencies: deps.map((name) => ({ name })),
    });
  }
  return { packages };
}

export function validateMetadataDependencies(metadata) {
  const violations = [];
  const pkgs = Array.isArray(metadata?.packages) ? metadata.packages : [];
  for (const [pkgName, banned] of Object.entries(FORBIDDEN_DEPS)) {
    const pkg = pkgs.find((p) => p.name === pkgName);
    if (!pkg) {
      violations.push(`Missing workspace package manifest: ${pkgName}`);
      continue;
    }
    const deps = new Set((pkg.dependencies || []).map((d) => d.name));
    for (const forbidden of banned) {
      if (deps.has(forbidden)) {
        violations.push(`${pkgName} must not depend on ${forbidden}`);
      }
    }
  }
  return violations;
}

export function validateSourceBoundaries(repoRoot) {
  const violations = [];
  for (const rel of REQUIRED_FACTORY_FILES) {
    if (!fs.existsSync(path.join(repoRoot, rel))) {
      violations.push(`Missing required factory config file: ${rel}`);
    }
  }
  for (const rule of SOURCE_RULES) {
    const rootDir = path.join(repoRoot, rule.dir);
    for (const file of listRustFiles(rootDir)) {
      const content = fs.readFileSync(file, 'utf8');
      const relFile = path.relative(repoRoot, file).split(path.sep).join('/');
      for (const check of rule.forbidden) {
        if (check.pattern.test(content)) {
          violations.push(`${relFile} contains forbidden reference ${check.label} (${rule.reason})`);
        }
      }
    }
  }
  return violations;
}

export function runArchitectureChecks(repoRoot = path.resolve(__dirname, '..')) {
  const metadata = loadWorkspaceDepsFromManifests(repoRoot);
  const violations = [
    ...validateMetadataDependencies(metadata),
    ...validateSourceBoundaries(repoRoot),
  ];
  if (violations.length > 0) {
    throw new Error(`Architecture check failed:\n- ${violations.join('\n- ')}`);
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
  runArchitectureChecks();
  console.log('Architecture boundary checks passed.');
}
