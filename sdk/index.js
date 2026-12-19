import { execFile } from 'node:child_process';
import {
  PLATFORMS,
  isSupported,
  resolveBinary,
} from '../scripts/resolve-binary.js';

export { PLATFORMS, isSupported, resolveBinary };

const DEFAULT_TIMEOUT_MS = 30_000;
const MAX_BUFFER_BYTES = 16 * 1024 * 1024;

export class BlinkError extends Error {
  constructor(message, details = {}) {
    super(message);
    this.name = 'BlinkError';
    this.code = details.code || 'E_IO';
    this.command = details.command ?? null;
    this.notebook = details.notebook ?? null;
    this.exitCode = details.exitCode ?? null;
    this.stderr = details.stderr ?? '';
    this.envelope = details.envelope ?? null;
    this.data = details.data ?? null;
  }
}

function normalizeWhereFilters(where) {
  if (!where) return [];
  if (Array.isArray(where)) {
    return where.map((entry) => {
      if (Array.isArray(entry) && entry.length === 2) {
        return `${entry[0]}=${entry[1]}`;
      }
      if (typeof entry === 'string') {
        return entry;
      }
      throw new BlinkError('invalid where filter entry', {
        code: 'E_USAGE',
      });
    });
  }
  if (typeof where === 'object') {
    const out = [];
    for (const [key, val] of Object.entries(where)) {
      if (val === undefined) continue;
      if (Array.isArray(val)) {
        for (const item of val) {
          out.push(`${key}=${item}`);
        }
      } else {
        out.push(`${key}=${val}`);
      }
    }
    return out;
  }
  throw new BlinkError('where filters must be an object or array', {
    code: 'E_USAGE',
  });
}

function normalizePropOps(options = {}) {
  const ops = Array.isArray(options.propOps)
    ? options.propOps.map((op) => ({ ...op }))
    : [];

  if (options.set && typeof options.set === 'object') {
    for (const [key, value] of Object.entries(options.set)) {
      if (value !== undefined) {
        ops.push({ op: 'set', key, value });
      }
    }
  }
  if (options.add && typeof options.add === 'object') {
    for (const [key, raw] of Object.entries(options.add)) {
      if (raw === undefined) continue;
      if (Array.isArray(raw)) {
        ops.push({ op: 'add', key, values: raw });
      } else {
        ops.push({ op: 'add', key, value: raw });
      }
    }
  }
  if (options.remove && typeof options.remove === 'object') {
    for (const [key, raw] of Object.entries(options.remove)) {
      if (raw === undefined) continue;
      if (Array.isArray(raw)) {
        ops.push({ op: 'remove', key, values: raw });
      } else {
        ops.push({ op: 'remove', key, value: raw });
      }
    }
  }
  if (Array.isArray(options.unset)) {
    for (const key of options.unset) {
      ops.push({ op: 'unset', key });
    }
  }
  return ops;
}

function tryParseJson(raw) {
  const trimmed = (raw || '').trim();
  if (!trimmed) return { ok: false, value: null };
  try {
    return { ok: true, value: JSON.parse(trimmed) };
  } catch {
    return { ok: false, value: null };
  }
}

function buildCliError(res, commandName, fallbackMessage) {
  const parsed = tryParseJson(res.stdout);
  if (
    parsed.ok &&
    typeof parsed.value === 'object' &&
    parsed.value !== null &&
    parsed.value.ok === false
  ) {
    const env = parsed.value;
    return new BlinkError(
      env.error?.message || `blink ${env.command || commandName} failed`,
      {
        code: env.error?.code || 'E_IO',
        command: env.command || commandName,
        notebook: env.notebook ?? null,
        exitCode: res.exitCode,
        stderr: res.stderr,
        envelope: env,
        data: env.data ?? null,
      },
    );
  }
  return new BlinkError(
    res.stderr.trim() || res.stdout.trim() || fallbackMessage,
    {
      code: 'E_IO',
      command: commandName,
      exitCode: res.exitCode,
      stderr: res.stderr,
    },
  );
}

function execBlink(binary, args, { env, input, timeoutMs }) {
  return new Promise((resolve) => {
    const child = execFile(
      binary,
      args,
      {
        env,
        encoding: 'utf8',
        windowsHide: true,
        timeout: timeoutMs,
        maxBuffer: MAX_BUFFER_BYTES,
      },
      (error, stdout = '', stderr = '') => {
        if (!error) {
          resolve({ exitCode: 0, stdout, stderr, spawnError: null });
          return;
        }
        if (typeof error.code === 'number') {
          resolve({ exitCode: error.code, stdout, stderr, spawnError: null });
          return;
        }
        resolve({
          exitCode: typeof error.status === 'number' ? error.status : null,
          stdout,
          stderr,
          spawnError: error,
        });
      },
    );

    if (child.stdin) {
      child.stdin.on('error', () => {});
      if (input !== undefined && input !== null) {
        child.stdin.end(String(input), 'utf8');
      } else {
        child.stdin.end();
      }
    }
  });
}

function pushGraphFilterArgs(args, options = {}) {
  if (options.depth !== undefined) {
    args.push('--depth', String(options.depth));
  }
  if (options.direction) {
    args.push('--direction', options.direction);
  }
  if (Array.isArray(options.kinds)) {
    for (const kind of options.kinds) {
      args.push('--kind', kind);
    }
  } else if (typeof options.kind === 'string') {
    args.push('--kind', options.kind);
  }
}

export class BlinkClient {
  constructor(options = {}) {
    this.binary = options.binary !== undefined ? options.binary : resolveBinary();
    this.home = options.home ?? null;
    this.cacheDir = options.cacheDir ?? null;
    this.notebook = options.notebook ?? null;
    this.env = options.env ? { ...options.env } : null;
    this.timeoutMs = options.timeoutMs ?? DEFAULT_TIMEOUT_MS;

    this.doc = {
      put: (relPath, content, opts) => this.#docPut(relPath, content, opts),
      get: (target, opts) => this.#docGet(target, opts),
      amend: (target, opts) => this.#docAmend(target, opts),
      supersede: (oldTarget, newContent, opts) =>
        this.#docSupersede(oldTarget, newContent, opts),
      retire: (target, opts) => this.#docRetire(target, opts),
      list: (opts) => this.#docList(opts),
      search: (query, opts) => this.#docSearch(query, opts),
      links: (target, opts) => this.#docLinks(target, opts),
      graph: (opts) => this.#docGraph(opts),
      path: (from, to, opts) => this.#docPath(from, to, opts),
      trailAppend: (target, opts) => this.#docTrailAppend(target, opts),
      trailShow: (target, opts) => this.#docTrailShow(target, opts),
      notebooks: (opts) => this.#docNotebooks(opts),
    };
  }

  #assertBinary() {
    if (!this.binary) {
      throw new BlinkError(
        `blink native binary not found for ${process.platform}-${process.arch}`,
        { code: 'E_BINARY_NOT_FOUND' },
      );
    }
    return this.binary;
  }

  #buildEnv() {
    const base = this.env ? { ...this.env } : { ...process.env };
    if (this.cacheDir) {
      base.BLINK_CACHE_DIR = this.cacheDir;
    }
    return base;
  }

  #prefixArgs(options = {}) {
    const args = [];
    const home = options.home !== undefined ? options.home : this.home;
    const notebook = options.notebook !== undefined ? options.notebook : this.notebook;
    if (home) {
      args.push('--home', String(home));
    }
    if (notebook) {
      args.push('--notebook', String(notebook));
    }
    return args;
  }

  async #runRaw(cmdArgs, options = {}) {
    const binary = this.#assertBinary();
    const fullArgs = [...this.#prefixArgs(options), ...cmdArgs];
    const res = await execBlink(binary, fullArgs, {
      env: this.#buildEnv(),
      input: options.input,
      timeoutMs: options.timeoutMs ?? this.timeoutMs,
    });
    if (res.spawnError) {
      throw new BlinkError(
        `blink command failed: ${res.spawnError.message}`,
        {
          code: 'E_IO',
          command: options.commandName ?? null,
          exitCode: res.exitCode,
          stderr: res.stderr,
        },
      );
    }
    return res;
  }

  async #runDocEnvelope(cmdArgs, options = {}) {
    const res = await this.#runRaw(['--json', ...cmdArgs], options);
    const parsed = tryParseJson(res.stdout);
    if (!parsed.ok || typeof parsed.value !== 'object' || parsed.value === null) {
      throw new BlinkError(
        res.stderr.trim() || res.stdout.trim() || `blink exited with status ${res.exitCode}`,
        {
          code: 'E_PARSE',
          command: options.commandName ?? null,
          exitCode: res.exitCode,
          stderr: res.stderr,
        },
      );
    }
    const env = parsed.value;
    if (!env.ok) {
      throw new BlinkError(
        env.error?.message || `blink ${env.command || ''} failed`,
        {
          code: env.error?.code || 'E_IO',
          command: env.command || options.commandName || null,
          notebook: env.notebook ?? null,
          exitCode: res.exitCode,
          stderr: res.stderr,
          envelope: env,
          data: env.data ?? null,
        },
      );
    }
    if (res.exitCode !== 0) {
      throw new BlinkError(
        `blink ${env.command || ''} exited with status ${res.exitCode}`,
        {
          code: 'E_IO',
          command: env.command || options.commandName || null,
          notebook: env.notebook ?? null,
          exitCode: res.exitCode,
          stderr: res.stderr,
          envelope: env,
          data: env.data ?? null,
        },
      );
    }
    return env;
  }

  async version() {
    const res = await this.#runRaw(['--version'], { commandName: 'version' });
    if (res.exitCode !== 0) {
      throw new BlinkError(res.stderr.trim() || `blink --version exited ${res.exitCode}`, {
        code: 'E_IO',
        command: 'version',
        exitCode: res.exitCode,
        stderr: res.stderr,
      });
    }
    return res.stdout.trim();
  }

  async capture(text, options = {}) {
    if (typeof text !== 'string' || !text.trim()) {
      throw new BlinkError('capture requires non-empty text', {
        code: 'E_USAGE',
        command: 'capture',
      });
    }
    const usePipe = text.includes('\n');
    const args = usePipe ? ['--json', 'block'] : ['--json', '--', '++', text];
    const res = await this.#runRaw(args, {
      ...options,
      input: usePipe ? text : undefined,
      commandName: 'capture',
    });
    if (res.exitCode !== 0) {
      throw buildCliError(res, 'capture', `blink capture exited ${res.exitCode}`);
    }
    const parsed = tryParseJson(res.stdout);
    if (!parsed.ok) {
      throw new BlinkError('invalid JSON from blink capture', {
        code: 'E_PARSE',
        command: 'capture',
        exitCode: res.exitCode,
        stderr: res.stderr,
      });
    }
    return parsed.value;
  }

  async search(query, options = {}) {
    if (typeof query !== 'string' || !query.trim()) {
      throw new BlinkError('search requires a non-empty query', {
        code: 'E_USAGE',
        command: 'search',
      });
    }
    const hasStructuredFilter =
      options.where !== undefined || options.prefix !== undefined;
    const args = ['--json'];
    if (options.limit !== undefined) {
      args.push('--limit', String(options.limit));
    }
    for (const kv of normalizeWhereFilters(options.where)) {
      args.push('--where', kv);
    }
    if (typeof options.prefix === 'string' && options.prefix.length > 0) {
      args.push('--prefix', options.prefix);
    }
    if (hasStructuredFilter) {
      args.push('--', 'doc', 'search', query);
    } else {
      if (options.explain) {
        args.push('--explain');
      }
      if (options.noIndex) {
        args.push('--no-index');
      }
      args.push('--', 'search', query);
    }
    const res = await this.#runRaw(args, { ...options, commandName: 'search' });
    if (res.exitCode !== 0) {
      throw buildCliError(res, 'search', `blink search exited ${res.exitCode}`);
    }
    const parsed = tryParseJson(res.stdout);
    if (!parsed.ok) {
      throw new BlinkError('invalid JSON from blink search', {
        code: 'E_PARSE',
        command: 'search',
        exitCode: res.exitCode,
        stderr: res.stderr,
      });
    }
    if (Array.isArray(parsed.value)) {
      return parsed.value;
    }
    if (
      parsed.value &&
      typeof parsed.value === 'object' &&
      parsed.value.ok === true &&
      Array.isArray(parsed.value.data?.results)
    ) {
      return parsed.value.data.results;
    }
    throw new BlinkError('invalid JSON from blink search', {
      code: 'E_PARSE',
      command: 'search',
      exitCode: res.exitCode,
      stderr: res.stderr,
    });
  }

  async doctor(options = {}) {
    const args = ['--json', 'doctor'];
    if (options.verify) {
      args.push('--verify');
    }
    const res = await this.#runRaw(args, { ...options, commandName: 'doctor' });
    const parsed = tryParseJson(res.stdout);
    if (!parsed.ok || typeof parsed.value !== 'object' || parsed.value === null) {
      throw new BlinkError(res.stderr.trim() || `blink doctor exited ${res.exitCode}`, {
        code: 'E_PARSE',
        command: 'doctor',
        exitCode: res.exitCode,
        stderr: res.stderr,
      });
    }
    if (parsed.value.ok === false) {
      throw buildCliError(res, 'doctor', `blink doctor exited ${res.exitCode}`);
    }
    if (res.exitCode !== 0 && options.throwOnVerifyFailure) {
      throw new BlinkError('blink doctor --verify reported verification failure', {
        code: 'E_VERIFY_FAILED',
        command: 'doctor',
        exitCode: res.exitCode,
        stderr: res.stderr,
        data: parsed.value,
      });
    }
    return parsed.value;
  }

  async reindex(options = {}) {
    const res = await this.#runRaw(['reindex'], { ...options, commandName: 'reindex' });
    if (res.exitCode !== 0) {
      throw new BlinkError(res.stderr.trim() || `blink reindex exited ${res.exitCode}`, {
        code: 'E_IO',
        command: 'reindex',
        exitCode: res.exitCode,
        stderr: res.stderr,
      });
    }
    return res.stdout.trim();
  }

  async batch(operations, options = {}) {
    if (!Array.isArray(operations)) {
      throw new BlinkError('batch requires an array of operations', {
        code: 'E_USAGE',
        command: 'batch',
      });
    }
    const ndjson = operations.map((op) => JSON.stringify(op)).join('\n') + (operations.length ? '\n' : '');
    const res = await this.#runRaw(['--batch'], {
      ...options,
      input: ndjson,
      commandName: 'batch',
    });
    const lines = res.stdout
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter(Boolean);
    const results = [];
    for (const line of lines) {
      const parsed = tryParseJson(line);
      if (!parsed.ok || typeof parsed.value !== 'object' || parsed.value === null) {
        throw new BlinkError('invalid NDJSON envelope from blink --batch', {
          code: 'E_PARSE',
          command: 'batch',
          exitCode: res.exitCode,
          stderr: res.stderr,
        });
      }
      results.push(parsed.value);
    }
    if (res.exitCode !== 0 && results.length === 0) {
      throw new BlinkError(res.stderr.trim() || `blink --batch exited ${res.exitCode}`, {
        code: 'E_IO',
        command: 'batch',
        exitCode: res.exitCode,
        stderr: res.stderr,
      });
    }
    return results;
  }

  async #docPut(relPath, content, options = {}) {
    if (typeof content !== 'string') {
      throw new BlinkError('doc.put requires string content', {
        code: 'E_USAGE',
        command: 'doc.put',
      });
    }
    const payload = {
      content,
      ...(options.expectRev !== undefined ? { expect_rev: options.expectRev } : {}),
      ...(options.createOnly !== undefined ? { create_only: Boolean(options.createOnly) } : {}),
    };
    return this.#runDocEnvelope(['--stdin', '--', 'doc', 'put', relPath], {
      ...options,
      input: JSON.stringify(payload),
      commandName: 'doc.put',
    });
  }

  async #docGet(target, options = {}) {
    const args = [];
    if (options.backlinks) {
      args.push('--backlinks');
    }
    args.push('--', 'doc', 'get', target);
    return this.#runDocEnvelope(args, { ...options, commandName: 'doc.get' });
  }

  async #docAmend(target, options = {}) {
    if (options.replaceBody !== undefined && typeof options.replaceBody !== 'string') {
      throw new BlinkError('doc.amend replaceBody must be a string', {
        code: 'E_USAGE',
        command: 'doc.amend',
      });
    }
    const propOps = normalizePropOps(options);
    const payload = {
      ...(options.expectRev !== undefined ? { expect_rev: options.expectRev } : {}),
      ...(propOps.length > 0 ? { prop_ops: propOps } : {}),
      ...(options.replaceBody !== undefined ? { replace_body: options.replaceBody } : {}),
    };
    return this.#runDocEnvelope(['--stdin', '--', 'doc', 'amend', target], {
      ...options,
      input: JSON.stringify(payload),
      commandName: 'doc.amend',
    });
  }

  async #docSupersede(oldTarget, newContent, options = {}) {
    if (typeof newContent !== 'string') {
      throw new BlinkError('doc.supersede requires string newContent', {
        code: 'E_USAGE',
        command: 'doc.supersede',
      });
    }
    const payload = {
      ...(options.expectRev !== undefined ? { expect_rev: options.expectRev } : {}),
      ...(options.to !== undefined ? { new_path: options.to } : {}),
      new_content: newContent,
      ...(options.updateOld !== undefined ? { update_old: Boolean(options.updateOld) } : {}),
      ...(options.opId !== undefined ? { op_id: options.opId } : {}),
      ...(options.actor !== undefined ? { actor: options.actor } : {}),
      ...(options.reason !== undefined ? { reason: options.reason } : {}),
    };
    return this.#runDocEnvelope(['--stdin', '--', 'doc', 'supersede', oldTarget], {
      ...options,
      input: JSON.stringify(payload),
      commandName: 'doc.supersede',
    });
  }

  async #docRetire(target, options = {}) {
    const args = [];
    if (options.expectRev !== undefined) {
      args.push('--expect-rev', String(options.expectRev));
    }
    if (options.reason) {
      args.push('--reason', String(options.reason));
    }
    if (options.actor) {
      args.push('--actor', String(options.actor));
    }
    args.push('--', 'doc', 'retire', target);
    return this.#runDocEnvelope(args, { ...options, commandName: 'doc.retire' });
  }

  async #docList(options = {}) {
    const args = [];
    for (const kv of normalizeWhereFilters(options.where)) {
      args.push('--where', kv);
    }
    if (options.prefix) {
      args.push('--prefix', options.prefix);
    }
    if (options.limit !== undefined) {
      args.push('--limit', String(options.limit));
    }
    args.push('--', 'doc', 'list');
    return this.#runDocEnvelope(args, { ...options, commandName: 'doc.list' });
  }

  async #docSearch(query, options = {}) {
    const args = [];
    for (const kv of normalizeWhereFilters(options.where)) {
      args.push('--where', kv);
    }
    if (options.prefix) {
      args.push('--prefix', options.prefix);
    }
    if (options.limit !== undefined) {
      args.push('--limit', String(options.limit));
    }
    args.push('--', 'doc', 'search');
    if (query) {
      args.push(query);
    }
    return this.#runDocEnvelope(args, { ...options, commandName: 'doc.search' });
  }

  async #docLinks(target, options = {}) {
    const args = [];
    pushGraphFilterArgs(args, options);
    args.push('--', 'doc', 'links', target);
    return this.#runDocEnvelope(args, { ...options, commandName: 'doc.links' });
  }

  async #docGraph(options = {}) {
    const args = [];
    pushGraphFilterArgs(args, options);
    for (const kv of normalizeWhereFilters(options.where)) {
      args.push('--where', kv);
    }
    if (options.prefix) {
      args.push('--prefix', options.prefix);
    }
    if (options.format) {
      args.push('--format', options.format);
    }
    if (options.orphans) {
      args.push('--orphans');
    }
    if (options.dangling) {
      args.push('--dangling');
    }
    if (options.cycles) {
      args.push('--cycles');
    }
    if (options.limit !== undefined) {
      args.push('--limit', String(options.limit));
    }
    args.push('--', 'doc', 'graph');
    if (options.target) {
      args.push(options.target);
    }
    if (options.format === 'text') {
      const res = await this.#runRaw(args, { ...options, commandName: 'doc.graph' });
      if (res.exitCode !== 0) {
        throw buildCliError(res, 'doc.graph', `blink doc.graph exited ${res.exitCode}`);
      }
      return res.stdout;
    }
    return this.#runDocEnvelope(args, { ...options, commandName: 'doc.graph' });
  }

  async #docPath(from, to, options = {}) {
    const args = [];
    pushGraphFilterArgs(args, options);
    args.push('--', 'doc', 'path', from, to);
    return this.#runDocEnvelope(args, { ...options, commandName: 'doc.path' });
  }

  async #docTrailAppend(target, options = {}) {
    const payload = {
      ...(options.op !== undefined ? { op: options.op } : {}),
      ...(options.actor !== undefined ? { actor: options.actor } : {}),
      ...(options.prevRev !== undefined ? { prev_rev: options.prevRev } : {}),
      ...(options.newRev !== undefined ? { new_rev: options.newRev } : {}),
      ...(options.opId !== undefined ? { op_id: options.opId } : {}),
      ...(options.note !== undefined ? { note: options.note } : {}),
    };
    return this.#runDocEnvelope(['--stdin', '--', 'doc', 'trail', 'append', target], {
      ...options,
      input: JSON.stringify(payload),
      commandName: 'doc.trail.append',
    });
  }

  async #docTrailShow(target, options = {}) {
    const args = ['--', 'doc', 'trail', 'show'];
    if (target) {
      args.push(target);
    }
    return this.#runDocEnvelope(args, { ...options, commandName: 'doc.trail.show' });
  }

  async #docNotebooks(options = {}) {
    return this.#runDocEnvelope(['--', 'doc', 'notebooks'], {
      ...options,
      commandName: 'doc.notebooks',
    });
  }
}

export function createClient(options = {}) {
  return new BlinkClient(options);
}
