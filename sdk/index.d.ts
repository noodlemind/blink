export interface PlatformSpec {
  platform: NodeJS.Platform;
  arch: NodeJS.Architecture;
  dir: string;
  exec: string;
}

export declare const PLATFORMS: readonly PlatformSpec[];

export interface ResolveBinaryOptions {
  platform?: NodeJS.Platform;
  arch?: NodeJS.Architecture;
  root?: string;
}

export declare function resolveBinary(options?: ResolveBinaryOptions): string | null;

export declare function isSupported(
  platform?: NodeJS.Platform,
  arch?: NodeJS.Architecture,
): boolean;

export type BlinkErrorCode =
  | 'E_USAGE'
  | 'E_NOT_FOUND'
  | 'E_CONFLICT'
  | 'E_INVALID_INPUT'
  | 'E_AMBIGUOUS'
  | 'E_IO'
  | 'E_BINARY_NOT_FOUND'
  | 'E_PARSE'
  | 'E_VERIFY_FAILED';

export interface DocEnvelopeErrorDetail {
  code: string;
  message: string;
}

export interface DocOkEnvelope<T> {
  schema_version: number;
  ok: true;
  command: string;
  notebook: string;
  id?: string | number | null;
  content_trust: 'untrusted';
  data: T;
}

export interface DocErrEnvelope {
  schema_version: number;
  ok: false;
  command: string;
  notebook: string;
  id?: string | number | null;
  content_trust: 'untrusted';
  error: DocEnvelopeErrorDetail;
  data?: unknown;
}

export type DocEnvelope<T = unknown> = DocOkEnvelope<T> | DocErrEnvelope;

export interface BlinkErrorDetails {
  code?: BlinkErrorCode | string;
  command?: string | null;
  notebook?: string | null;
  exitCode?: number | null;
  stderr?: string;
  envelope?: DocErrEnvelope | null;
  data?: unknown;
}

export declare class BlinkError extends Error {
  code: string;
  command: string | null;
  notebook: string | null;
  exitCode: number | null;
  stderr: string;
  envelope: DocErrEnvelope | null;
  data: unknown;
  constructor(message: string, details?: BlinkErrorDetails);
}

export interface BlinkClientOptions {
  binary?: string | null;
  home?: string;
  cacheDir?: string;
  notebook?: string;
  env?: Record<string, string | undefined>;
  timeoutMs?: number;
}

export interface CommandOptions {
  home?: string;
  notebook?: string;
  timeoutMs?: number;
}

export interface NoteRef {
  id: string;
  docid: string;
  timestamp: string;
  filepath: string;
  line_start: number;
  line_end: number;
  note_text: string;
  rev: string;
}

export interface SearchOptions extends CommandOptions {
  limit?: number;
  explain?: boolean;
  noIndex?: boolean;
  where?: WhereFilterInput;
  prefix?: string;
}

export interface SearchMatch {
  display: string;
  docid: string;
  path: string;
  line_start: number;
  score: number;
}

export interface DoctorOptions extends CommandOptions {
  verify?: boolean;
  throwOnVerifyFailure?: boolean;
}

export interface DoctorIssue {
  code: string;
  severity: 'warning' | 'error';
  message: string;
  path?: string;
}

export interface DoctorVerification {
  ok: boolean;
  checked_files: number;
  duplicate_ids: number;
  pending_wal_entries: number;
  index_mismatches: number;
  issues: DoctorIssue[];
}

export interface DoctorReport {
  home: string;
  notebook: string;
  index_path: string;
  doc_count: number;
  index_exists: boolean;
  queue_pending: number;
  fallback_pending: number;
  recovery_pending: number;
  flushed_queue: number;
  archived_files: number;
  suggest_reindex: boolean;
  suggest_flush: boolean;
  verification?: DoctorVerification;
}

export type WhereFilterInput =
  | Record<string, string | number | boolean | Array<string | number | boolean> | undefined>
  | Array<string | [string, string | number | boolean]>;

export interface DocPutOptions extends CommandOptions {
  expectRev?: string | null;
  createOnly?: boolean;
}

export interface DocPutReceipt {
  path: string;
  rel_path: string;
  stable_id: string | null;
  docid: string | null;
  prev_rev: string | null;
  rev: string | null;
}

export interface DocGetOptions extends CommandOptions {
  backlinks?: boolean;
}

export interface DocBacklink {
  source_docid: string;
  source_path: string;
  source_label: string;
  source_line: number;
  parent_text: string;
  line_text: string;
  child_lines: string[];
}

export interface DocView {
  path: string;
  rel_path: string;
  stable_id: string | null;
  docid: string | null;
  rev: string;
  title: string;
  frontmatter: Record<string, unknown>;
  body: string;
  backlinks: DocBacklink[];
  superseded_by: string[];
}

export type PropOpInput =
  | { op: 'set'; key: string; value: unknown }
  | { op: 'add' | 'remove'; key: string; value?: unknown; values?: unknown[] }
  | { op: 'unset'; key: string };

export interface DocAmendOptions extends CommandOptions {
  expectRev: string;
  propOps?: PropOpInput[];
  set?: Record<string, unknown>;
  add?: Record<string, unknown>;
  remove?: Record<string, unknown>;
  unset?: string[];
  replaceBody?: string;
}

export interface DocAmendReceipt {
  path: string;
  rel_path: string;
  stable_id: string | null;
  prev_rev: string | null;
  rev: string | null;
}

export interface DocSupersedeOptions extends CommandOptions {
  expectRev: string;
  to: string;
  updateOld?: boolean;
  opId?: string;
  actor?: string;
  reason?: string;
}

export interface DocSupersedeReceipt {
  old_rel_path: string;
  old_prev_rev: string;
  old_new_rev: string | null;
  new_rel_path: string;
  new_rev: string;
  new_stable_id: string | null;
  trail_path: string;
}

export interface DocRetireOptions extends CommandOptions {
  expectRev: string;
  reason?: string;
  actor?: string;
}

export interface DocRetireReceipt {
  path: string;
  rel_path: string;
  stable_id: string | null;
  prev_rev: string;
  new_rev: string;
  trail_path: string;
}

export interface DocSummary {
  path: string;
  rel_path: string;
  stable_id: string | null;
  rev: string;
  title: string;
  frontmatter: Record<string, unknown>;
  score: number;
}

export interface DocListOptions extends CommandOptions {
  where?: WhereFilterInput;
  prefix?: string;
  limit?: number;
}

export interface DocSearchOptions extends CommandOptions {
  where?: WhereFilterInput;
  prefix?: string;
  limit?: number;
}

export interface DocListData {
  results: DocSummary[];
}

export type GraphDirection = 'in' | 'out' | 'both';
export type GraphFormat = 'text' | 'json' | 'mermaid' | 'dot';

export interface DocEdge {
  src_path: string;
  src_line: number;
  kind: string;
  dst: string;
  dst_path: string | null;
}

export interface DocLinksOptions extends CommandOptions {
  depth?: number;
  direction?: GraphDirection;
  kind?: string;
  kinds?: string[];
}

export interface DocLinksData {
  edges: DocEdge[];
}

export interface GraphNode {
  id: string;
  rel_path: string | null;
  stable_id: string | null;
  title: string;
  kind: string | null;
  status: string | null;
  resolved: boolean;
  in_degree: number;
  out_degree: number;
}

export interface DocGraphOptions extends DocLinksOptions {
  target?: string;
  where?: WhereFilterInput;
  prefix?: string;
  format?: GraphFormat;
  orphans?: boolean;
  dangling?: boolean;
  cycles?: boolean;
  limit?: number;
}

export interface DocGraphData {
  nodes: GraphNode[];
  edges: DocEdge[];
  orphans?: GraphNode[];
  dangling?: DocEdge[];
  cycles?: string[][];
  format?: GraphFormat;
  rendered?: string;
}

export interface DocPathData {
  found: boolean;
  from: string;
  to: string;
  hops: number;
  nodes: GraphNode[];
  edges: DocEdge[];
}

export interface TrailAppendOptions extends CommandOptions {
  op?: string;
  actor?: string;
  prevRev?: string;
  newRev?: string;
  opId?: string;
  note?: string;
}

export interface TrailEvent {
  path: string;
  rel_path: string;
  target: string;
  op: string;
  at: string;
  actor: string | null;
  prev_rev: string | null;
  new_rev: string | null;
  op_id: string | null;
  note: string | null;
}

export interface TrailShowData {
  events: TrailEvent[];
}

export interface NotebookEntry {
  name: string;
  path: string;
  active: boolean;
  registered: boolean;
}

export interface DocNotebooksData {
  notebooks: NotebookEntry[];
}

export interface BatchRequest {
  id?: string | number | null;
  op: string;
  notebook?: string;
  args?: Record<string, unknown>;
}

export interface BlinkDocNamespace {
  put(
    relPath: string,
    content: string,
    options?: DocPutOptions,
  ): Promise<DocOkEnvelope<DocPutReceipt>>;
  get(target: string, options?: DocGetOptions): Promise<DocOkEnvelope<DocView>>;
  amend(
    target: string,
    options: DocAmendOptions,
  ): Promise<DocOkEnvelope<DocAmendReceipt>>;
  supersede(
    oldTarget: string,
    newContent: string,
    options: DocSupersedeOptions,
  ): Promise<DocOkEnvelope<DocSupersedeReceipt>>;
  retire(
    target: string,
    options: DocRetireOptions,
  ): Promise<DocOkEnvelope<DocRetireReceipt>>;
  list(options?: DocListOptions): Promise<DocOkEnvelope<DocListData>>;
  search(
    query?: string,
    options?: DocSearchOptions,
  ): Promise<DocOkEnvelope<DocListData>>;
  links(
    target: string,
    options?: DocLinksOptions,
  ): Promise<DocOkEnvelope<DocLinksData>>;
  graph(options: DocGraphOptions & { format: 'text' }): Promise<string>;
  graph(options?: DocGraphOptions): Promise<DocOkEnvelope<DocGraphData>>;
  path(
    from: string,
    to: string,
    options?: DocLinksOptions,
  ): Promise<DocOkEnvelope<DocPathData>>;
  trailAppend(
    target: string,
    options?: TrailAppendOptions,
  ): Promise<DocOkEnvelope<TrailEvent>>;
  trailShow(
    target?: string,
    options?: CommandOptions,
  ): Promise<DocOkEnvelope<TrailShowData>>;
  notebooks(options?: CommandOptions): Promise<DocOkEnvelope<DocNotebooksData>>;
}

export declare class BlinkClient {
  readonly binary: string | null;
  readonly home: string | null;
  readonly cacheDir: string | null;
  readonly notebook: string | null;
  readonly timeoutMs: number;
  readonly doc: BlinkDocNamespace;

  constructor(options?: BlinkClientOptions);
  version(): Promise<string>;
  capture(text: string, options?: CommandOptions): Promise<NoteRef>;
  search(
    query: string,
    options: SearchOptions & { where: WhereFilterInput },
  ): Promise<DocSummary[]>;
  search(
    query: string,
    options: SearchOptions & { prefix: string },
  ): Promise<DocSummary[]>;
  search(query: string, options?: SearchOptions): Promise<SearchMatch[]>;
  doctor(options?: DoctorOptions): Promise<DoctorReport>;
  reindex(options?: CommandOptions): Promise<string>;
  batch(
    operations: BatchRequest[],
    options?: CommandOptions,
  ): Promise<DocEnvelope[]>;
}

export declare function createClient(options?: BlinkClientOptions): BlinkClient;
