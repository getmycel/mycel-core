/**
 * `@mycel/engine`: the Typst engine (Rust → WebAssembly) with a typed API and
 * the host loop: compile → fetch what the document asked for (packages,
 * `@mycel/sdk` resources) → resolve → recompile.
 *
 * Run it in a Web Worker in the browser: `compile()` is synchronous.
 */
import init, {
  WasmEngine,
  blocksToTypst as wasmBlocksToTypst,
  typstToBlocks as wasmTypstToBlocks,
  highlightTypst as wasmHighlightTypst,
} from "../pkg/mycel_engine_wasm.js";

export * from "./convert";

export type Severity = "error" | "warning";

export interface Diagnostic {
  severity: Severity;
  message: string;
  hints: string[];
  /** e.g. `/main.typ` or `@preview/foo:0.1.0/lib.typ`. */
  file: string | null;
  /** Byte range `[start, end)` in `file`. */
  range: [number, number] | null;
}

export type Request =
  | { type: "package"; spec: string }
  | { type: "resource"; kind: string; key: string; descriptor: Record<string, unknown> }
  /** A font family the document names but the engine lacks (lowercase, e.g. `tex gyre termes`). */
  | { type: "font"; family: string };

/** The same id for the same package, font or resource. */
export function requestId(request: Request): string {
  if (request.type === "package") return `p:${request.spec}`;
  if (request.type === "font") return `f:${request.family}`;
  return `r:${request.kind}:${request.key}`;
}

/** What a request is after, for people: `@preview/x:1.0.0`, `font inter`, or the resource's URL. */
export function describeRequest(request: Request): string {
  if (request.type === "package") return request.spec;
  if (request.type === "font") return `font ${request.family}`;
  const url = request.descriptor.url;
  return typeof url === "string" ? url : request.kind;
}

/**
 * Safety cap on fetch-and-retry rounds. Progress is what keeps a loop going
 * (see `MycelEngine.settle`); Universe templates need up to about 18 rounds,
 * as packages pull in packages one level at a time.
 */
const MAX_SETTLE_ROUNDS = 50;

/** A compile for Typst's HTML target (see `MycelEngine.html`). */
export interface HtmlOutput {
  /** The page, or `null` if the HTML compile or export failed. */
  html: string | null;
  /** Errors and warnings, including what HTML export ignored. */
  diagnostics: Diagnostic[];
}

export interface CompileOutput {
  /** Whether a document was produced; if not, keep showing the previous one. */
  ok: boolean;
  /** One SVG string per page. */
  pages: string[];
  /**
   * A key per page that changes with the page's content: a preview can leave
   * pages whose key it already shows alone.
   */
  pageKeys: string[];
  diagnostics: Diagnostic[];
  requests: Request[];
  /**
   * The project files this compile read, as absolute paths
   * (`/assets/photo.png`), sorted; `/main.typ` is left out.
   */
  filesRead: string[];
}

export type ResourceResponse =
  | { status: "ok"; code: number; contentType: string; body: Uint8Array }
  | { status: "error"; message: string };

/** Where a block ended up in the serialized Typst. */
export interface BlockSpan {
  path: number[];
  id: string | null;
  start: number;
  end: number;
}

export interface Serialized {
  source: string;
  spans: BlockSpan[];
}

/** How a function parameter is passed. */
export type ParamKind = "positional" | "named" | "variadic";

/** A parameter of a package function. */
export interface ParamDoc {
  /** `null` for a destructuring pattern or an anonymous sink. */
  name: string | null;
  kind: ParamKind;
  /** The default as Typst code (`[Paper Title]`, `"en"`), when there is one. */
  default: string | null;
}

/** A function a package exports (`MycelEngine.packageFunctions`). */
export interface FunctionInfo {
  /** The name it is exported under. */
  name: string;
  /** Its `///` doc comment, when it has one. */
  docs: string | null;
  params: ParamDoc[];
  /**
   * Defined elsewhere and only passed on (a package it imports with `*`, or
   * one of Typst's own functions); menus of the package's functions skip it.
   */
  reexported?: boolean;
}

/** An argument a plugin command fills in (`[[tool.mycel.commands]] args`). */
export interface PluginCommandArg {
  name: string;
  /** `string`, `number`, `bool` or `content`: how the inserted value is written. */
  type: string;
  /** Passed by position rather than by name. */
  positional: boolean;
  /** A value to start with. */
  placeholder: string | null;
}

/** A slash command a plugin adds. */
export interface PluginCommand {
  /** What the slash menu matches, e.g. `github`. */
  name: string;
  /** What it shows, e.g. `GitHub repo card`. */
  label: string;
  description: string | null;
  /** The package function it inserts a call to. */
  call: string;
  args: PluginCommandArg[];
}

/** A plugin as its `[tool.mycel]` manifest describes it (`MycelEngine.pluginManifest`). */
export interface PluginManifest {
  /** The package, e.g. `@mycel/github-card:0.1.0`. */
  spec: string;
  description: string | null;
  /** What it may do, shown for approval when it is installed. */
  permissions: { http: string[] };
  commands: PluginCommand[];
}

/** One of a template package's starters (a thesis and a report, say). */
export interface TemplateChoice {
  name: string;
  /** Its main file, relative to the template directory. */
  entrypoint: string;
  thumbnail: string | null;
}

/** A template's starter files (`MycelEngine.templateStarter`). */
export interface TemplateStarter {
  /** The main file, relative to the template directory, e.g. `main.typ`. */
  entrypoint: string;
  /** Its Typst source. */
  source: string;
  /** The template directory's other files, relative to it. */
  files: { path: string; data: Uint8Array }[];
  /** The package's starters when it has more than one; empty otherwise. */
  starters: TemplateChoice[];
}

/** A template in the gallery (`templateCatalog`). */
export interface TemplateEntry {
  name: string;
  version: string;
  /** `@preview/name:version`. */
  spec: string;
  description: string;
  keywords: string[];
  categories: string[];
  /** A small preview image of the starter, when the package has one. */
  thumbnailUrl: string | null;
}

/** Typst Universe's package index (about 2.5 MB of JSON). */
export const UNIVERSE_INDEX_URL = "https://packages.typst.org/preview/index.json";

/** Compares dotted versions numerically (`0.10.0` > `0.9.2`). */
function compareVersions(a: string, b: string): number {
  const pa = a.split(".").map(Number);
  const pb = b.split(".").map(Number);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const d = (pa[i] ?? 0) - (pb[i] ?? 0);
    if (d) return d;
  }
  return 0;
}

/**
 * The templates in a Universe index (`UNIVERSE_INDEX_URL`): the newest
 * version of every package with a `[template]` section, sorted by name.
 */
export function templateCatalog(index: readonly unknown[]): TemplateEntry[] {
  type Raw = {
    name?: unknown;
    version?: unknown;
    description?: unknown;
    keywords?: unknown;
    categories?: unknown;
    template?: { thumbnail?: unknown } | null;
  };
  const latest = new Map<string, Raw & { name: string; version: string }>();
  for (const item of index as Raw[]) {
    if (!item?.template || typeof item.name !== "string" || typeof item.version !== "string") continue;
    const seen = latest.get(item.name);
    if (!seen || compareVersions(item.version, seen.version) > 0) {
      latest.set(item.name, item as Raw & { name: string; version: string });
    }
  }
  const strings = (value: unknown) => (Array.isArray(value) ? value.filter((v) => typeof v === "string") : []);
  return [...latest.values()]
    .map((p) => ({
      name: p.name,
      version: p.version,
      spec: `@preview/${p.name}:${p.version}`,
      description: typeof p.description === "string" ? p.description : "",
      keywords: strings(p.keywords),
      categories: strings(p.categories),
      thumbnailUrl: p.template?.thumbnail
        ? `https://packages.typst.org/preview/thumbnails/${p.name}-${p.version}-small.webp`
        : null,
    }))
    .sort((a, b) => a.name.localeCompare(b.name));
}

/** Where a click in the preview leads (`MycelEngine.jumpFromClick`). */
export type Jump =
  /** A byte offset in a source file, e.g. `/doc.typ`. */
  | { type: "file"; file: string; offset: number }
  /** An external link. */
  | { type: "url"; url: string }
  /** An internal link: zero-based page, points from its top left. */
  | { type: "position"; page: number; x: number; y: number };

/** A point on a page: zero-based page, points from its top left. */
/**
 * A rectangle on a page, in points from its top left corner (the units of
 * the page SVG's `viewBox`).
 */
export interface PageRect {
  page: number;
  x: number;
  y: number;
  width: number;
  height: number;
  /** The block filled this whole page (a template's cover or title page). */
  whole?: boolean;
  /** The page has several text columns and this is the block's own column. */
  column?: boolean;
}

/** `MycelEngine.editorRegions`: where blocks are, and pages to crop them from. */
export interface EditorRegions {
  /** Per range, as `regions` gives them. */
  rects: PageRect[][];
  /** Pages to crop from instead of the preview's, without the boxes around cropped blocks. */
  pages: { page: number; svg: string }[];
  /** The widest drawn area of the pages (the text area, roughly); absent when nothing is drawn. */
  textArea?: TextArea;
}

/** Where a document's text sits on its widest page, in points (`EditorRegions.textArea`). */
export interface TextArea {
  pageWidth: number;
  /** From the page's left edge to the text. */
  left: number;
  /** From the text to the page's right edge. */
  right: number;
}

/** A page of a block rendered on its own (`MycelEngine.renderSnippet`). */
export interface SnippetPage {
  svg: string;
  /** The block's areas on this page (`page` is always 0). */
  rects: PageRect[];
}

/** How a run of text is set (`MycelEngine.texts`). */
export interface TextStyle {
  family: string;
  /** Points. */
  size: number;
  /** 100–900. */
  weight: number;
  italic: boolean;
  /** `#rrggbb`, when the fill is a solid colour. */
  color: string | null;
}

/** The text a source range produced, and the style of its longest run. */
export interface RangeText {
  text: string;
  style: TextStyle | null;
}

export interface PagePoint {
  page: number;
  x: number;
  y: number;
}

/** Above this many cells (text × source characters), alignment falls back to a greedy match. */
const MAX_ALIGN_CELLS = 4_000_000;

/**
 * How many characters of a block's Typst `source` come before the point that
 * matches the end of `textPrefix`, the block's plain text up to a caret. The
 * two are aligned by their longest common subsequence (markup has no
 * counterpart in the text); the answer is the shortest source prefix that
 * already holds the whole alignment. The inverse of `textOffsetFromSource`
 * in `@mycel/editor`.
 */
export function sourceOffsetFromText(textPrefix: string, source: string): number {
  const txt = [...textPrefix];
  const src = [...source];
  if (txt.length * src.length > MAX_ALIGN_CELLS) {
    let j = 0;
    for (const c of txt) {
      while (j < src.length && src[j] !== c) j++;
      if (j < src.length) j++;
    }
    return j;
  }
  // row[j]: longest common subsequence of the text so far and src[..j].
  let row = new Array<number>(src.length + 1).fill(0);
  for (const c of txt) {
    const next = new Array<number>(src.length + 1).fill(0);
    for (let j = 1; j <= src.length; j++) {
      next[j] = c === src[j - 1] ? row[j - 1] + 1 : Math.max(row[j], next[j - 1]);
    }
    row = next;
  }
  const best = row[src.length];
  return row.findIndex((length) => length === best);
}

/**
 * The byte offset in the serialized document (`source`, UTF-8) of a caret
 * given as the path of the block it is in (down to its textblock) and that
 * textblock's text before it. The innermost span on the path is used, so a
 * path into a block the serializer didn't record still lands near it.
 * `undefined` when no span lies on the path.
 */
export function cursorOffset(
  spans: readonly BlockSpan[],
  source: Uint8Array,
  path: readonly number[],
  textBefore: string,
): number | undefined {
  let best: BlockSpan | undefined;
  for (const span of spans) {
    if (span.path.length > path.length || !span.path.every((index, i) => index === path[i])) continue;
    if (!best || span.path.length > best.path.length) best = span;
  }
  if (!best) return undefined;
  const block = new TextDecoder().decode(source.subarray(best.start, best.end));
  const chars = sourceOffsetFromText(textBefore, block);
  return best.start + new TextEncoder().encode([...block].slice(0, chars).join("")).length;
}

/**
 * The innermost block whose serialized source contains `offset`, or
 * `undefined`. Spans nest (a list contains its items), so the shortest
 * containing span wins.
 */
export function blockAt(spans: readonly BlockSpan[], offset: number): BlockSpan | undefined {
  let best: BlockSpan | undefined;
  for (const span of spans) {
    if (offset < span.start || offset >= span.end) continue;
    if (!best || span.end - span.start < best.end - best.start) best = span;
  }
  return best;
}

/** A diagnostic located on a block of the serialized document. */
export interface LocatedDiagnostic {
  diagnostic: Diagnostic;
  /** The block's path (`BlockSpan.path`), or `null` outside any block (template header, other files). */
  path: number[] | null;
}

/**
 * Locate diagnostics on blocks: those in `docFile` (the serialized document,
 * whose byte offsets `spans` uses) land on the innermost block containing
 * their start; the rest get `path: null`.
 */
export function locateDiagnostics(
  diagnostics: readonly Diagnostic[],
  spans: readonly BlockSpan[],
  docFile = "/doc.typ",
): LocatedDiagnostic[] {
  return diagnostics.map((diagnostic) => {
    const start = diagnostic.file === docFile ? diagnostic.range?.[0] : undefined;
    const span = start === undefined ? undefined : blockAt(spans, start);
    return { diagnostic, path: span?.path ?? null };
  });
}

/** A block document in Tiptap JSON form. */
export type BlockDoc = { type: "doc"; [key: string]: unknown };

/** Fetches what compilation asks for. In the app this goes through the Mycel server. */
export interface Fetcher {
  /** A Typst package archive (`.tar.gz`) for a spec like `@preview/cetz:0.4.0`. */
  package(spec: string): Promise<Uint8Array>;
  /** An `@mycel/sdk` resource, e.g. kind `http` with `{ url, method, headers }`. */
  resource(kind: string, descriptor: Record<string, unknown>): Promise<ResourceResponse>;
  /**
   * The font files of a family, from the font store; empty when the store
   * doesn't have it. Without this, missing fonts stay missing.
   */
  font?(family: string): Promise<Uint8Array[]>;
  /**
   * The family that stands in for `family` (lowercase, e.g. `tex gyre termes`
   * for `times new roman`), or `undefined` when there is none.
   */
  fontAlias?(family: string): Promise<string | undefined>;
}

let ready: Promise<unknown> | undefined;

/**
 * Load the WebAssembly module once. Pass the `.wasm` bytes or URL; in a
 * bundler the default URL next to the JS glue works.
 */
export function initEngine(wasm?: BufferSource | URL | string): Promise<unknown> {
  ready ??= init(wasm === undefined ? undefined : { module_or_path: wasm });
  return ready;
}

/** Serialize a block document to Typst (with block spans). */
export function blocksToTypst(doc: BlockDoc): Serialized {
  return JSON.parse(wasmBlocksToTypst(JSON.stringify(doc)));
}

/**
 * Typst `source` as highlighted HTML: a `<code>` with the text escaped and
 * tokens in `<span class="typ-…">` (Typst's own highlighter). `math` reads
 * the source as the inside of an equation.
 */
export function highlightTypst(source: string, math = false): string {
  return wasmHighlightTypst(source, math);
}

/** Import Typst source as a block document. */
export function typstToBlocks(source: string): BlockDoc {
  return JSON.parse(wasmTypstToBlocks(source));
}

/** Package specs → URL on Typst Universe (the server will proxy this later). */
export function universeUrl(spec: string): string {
  const match = /^@([^/]+)\/([^:]+):(.+)$/.exec(spec);
  if (!match) throw new Error(`invalid package spec: ${spec}`);
  const [, namespace, name, version] = match;
  return `https://packages.typst.org/${namespace}/${name}-${version}.tar.gz`;
}

/**
 * The Typst engine itself, behind an async interface so it can run as
 * WebAssembly (`wasmCore`, in a worker) or natively (the Tauri desktop app
 * implements it with commands). Values cross as plain data; `MycelEngine`
 * adds the fetch loop on top.
 */
export interface EngineCore {
  /** Where the engine runs: WebAssembly in this JS runtime, or natively in the app. */
  readonly kind: "wasm" | "native";
  /** Whether the default fonts are built in (native); otherwise add them with `addFont`. */
  readonly embedsFonts: boolean;
  setMain(source: string): Promise<void>;
  setFile(path: string, data: Uint8Array): Promise<void>;
  /** Returns whether the file existed. */
  removeFile(path: string): Promise<boolean>;
  /** Returns how many font faces were added. */
  addFont(data: Uint8Array): Promise<number>;
  /** Make family `target`'s faces answer to `alias` too. Returns how many faces; 0 when `target` isn't loaded. */
  aliasFamily(alias: string, target: string): Promise<number>;
  addPackageArchive(spec: string, archive: Uint8Array): Promise<void>;
  resolveResource(kind: string, key: string, response: ResourceResponse): Promise<void>;
  setContext(name: string, data: Uint8Array): Promise<void>;
  setToday(year: number, month: number, day: number): Promise<void>;
  jumpFromClick(page: number, x: number, y: number): Promise<Jump | null>;
  /** Where the text at byte `offset` of `path` appears in the last good document. */
  jumpFromCursor(path: string, offset: number): Promise<PagePoint[]>;
  /**
   * Where each byte range of project file `path` appears in the last
   * successful compile: per range, at most one rectangle per page.
   */
  regions(path: string, ranges: readonly (readonly [number, number])[], pad: number): Promise<PageRect[][]>;
  /** `regions` for the editor's crops, with the pages to crop from where the preview's won't do. */
  editorRegions(path: string, ranges: readonly (readonly [number, number])[], pad: number): Promise<EditorRegions>;
  renderSnippet(main: string, path: string, source: string, start: number, end: number, pad: number): Promise<SnippetPage[]>;
  layoutRegions(main: string, path: string, source: string, ranges: readonly (readonly [number, number])[], pad: number): Promise<EditorRegions>;
  usedPackages(): Promise<string[]>;
  packagePaths(spec: string): Promise<string[]>;
  packageFile(spec: string, path: string): Promise<Uint8Array | undefined>;
  /**
   * The text each byte range of project file `path` produced in the last
   * successful compile (a citation as its style formats it, a numbered heading).
   */
  texts(path: string, ranges: readonly (readonly [number, number])[]): Promise<RangeText[]>;
  /**
   * Compile. A page the previous successful compile returned may come back
   * as an empty string; `MycelEngine.compile` fills it in from its key.
   */
  compile(): Promise<CompileOutput>;
  packageFunctions(spec: string): Promise<{ functions: FunctionInfo[]; requests: Request[] }>;
  /** The `[tool.mycel]` manifest of `spec`; while `requests` isn't empty, fetch them and ask again. */
  pluginManifest(spec: string): Promise<PluginManifest & { requests: Request[] }>;
  templateStarter(
    spec: string,
    entrypoint?: string,
  ): Promise<{ entrypoint: string; source: string; files: string[]; starters: TemplateChoice[]; requests: Request[] }>;
  templateFile(spec: string, path: string): Promise<Uint8Array | undefined>;
  pdf(): Promise<Uint8Array>;
  html(): Promise<HtmlOutput>;
  blocksToTypst(doc: BlockDoc): Promise<Serialized>;
  typstToBlocks(source: string): Promise<BlockDoc>;
  /** See `highlightTypst`. */
  highlight(source: string, math: boolean): Promise<string>;
}

/** The WebAssembly engine as an `EngineCore`. Call `initEngine` first. */
export function wasmCore(): EngineCore {
  const inner = new WasmEngine();
  return {
    kind: "wasm",
    embedsFonts: false,
    setMain: async (source) => inner.setMain(source),
    setFile: async (path, data) => inner.setFile(path, data),
    removeFile: async (path) => inner.removeFile(path),
    addFont: async (data) => inner.addFont(data),
    aliasFamily: async (alias, target) => inner.aliasFamily(alias, target),
    addPackageArchive: async (spec, archive) => void inner.addPackageArchive(spec, archive),
    async resolveResource(kind, key, response) {
      if (response.status === "ok") {
        inner.resolveResourceBytes(kind, key, response.code, response.contentType, response.body);
      } else {
        inner.resolveResource(kind, key, JSON.stringify(response));
      }
    },
    setContext: async (name, data) => inner.setContext(name, data),
    setToday: async (year, month, day) => inner.setToday(year, month, day),
    compile: async () => JSON.parse(inner.compile()),
    jumpFromClick: async (page, x, y) => JSON.parse(inner.jumpFromClick(page, x, y)),
    jumpFromCursor: async (path, offset) => JSON.parse(inner.jumpFromCursor(path, offset)),
    regions: async (path, ranges, pad) => JSON.parse(inner.regions(path, JSON.stringify(ranges), pad)),
    editorRegions: async (path, ranges, pad) => JSON.parse(inner.editorRegions(path, JSON.stringify(ranges), pad)),
    renderSnippet: async (main, path, source, start, end, pad) =>
      JSON.parse(inner.renderSnippet(main, path, source, start, end, pad)),
    layoutRegions: async (main, path, source, ranges, pad) =>
      JSON.parse(inner.layoutRegions(main, path, source, JSON.stringify(ranges), pad)),
    usedPackages: async () => JSON.parse(inner.usedPackages()),
    packagePaths: async (spec) => JSON.parse(inner.packagePaths(spec)),
    packageFile: async (spec, path) => inner.packageFile(spec, path),
    texts: async (path, ranges) => JSON.parse(inner.texts(path, JSON.stringify(ranges))),
    packageFunctions: async (spec) => JSON.parse(inner.packageFunctions(spec)),
    pluginManifest: async (spec) => JSON.parse(inner.pluginManifest(spec)),
    templateStarter: async (spec, entrypoint) => JSON.parse(inner.templateStarter(spec, entrypoint)),
    templateFile: async (spec, path) => inner.templateFile(spec, path),
    pdf: async () => inner.pdf(),
    html: async () => JSON.parse(inner.html()),
    blocksToTypst: async (doc) => blocksToTypst(doc),
    typstToBlocks: async (source) => typstToBlocks(source),
    highlight: async (source, math) => highlightTypst(source, math),
  };
}

/** An engine core plus the request/resolve loop. */
export class MycelEngine {
  /** Requests being fetched, so repeated compiles don't fetch twice. */
  private inFlight = new Map<string, Promise<void>>();
  private today: Promise<void>;
  /** The last successful compile's SVGs by page key, to fill in reused pages. */
  private pageCache = new Map<string, string>();

  /** With no `core`, the WebAssembly engine (call `initEngine` first). */
  constructor(
    private readonly fetcher: Fetcher,
    readonly core: EngineCore = wasmCore(),
  ) {
    const now = new Date();
    this.today = core.setToday(now.getFullYear(), now.getMonth() + 1, now.getDate());
  }

  setMain(source: string): Promise<void> {
    return this.core.setMain(source);
  }

  addFont(data: Uint8Array): Promise<number> {
    return this.core.addFont(data);
  }

  setFile(path: string, data: Uint8Array): Promise<void> {
    return this.core.setFile(path, data);
  }

  /** Remove a project file; returns whether it existed. */
  removeFile(path: string): Promise<boolean> {
    return this.core.removeFile(path);
  }

  setContext(name: string, value: unknown): Promise<void> {
    return this.core.setContext(name, new TextEncoder().encode(JSON.stringify(value)));
  }

  /** One compile; every page comes with its SVG. */
  async compile(): Promise<CompileOutput> {
    await this.today;
    const output = await this.core.compile();
    if (!output.ok) return output;
    const keys = output.pageKeys ?? [];
    const pages = output.pages.map((svg, i) => svg || (this.pageCache.get(keys[i]) ?? ""));
    this.pageCache = new Map(keys.map((key, i) => [key, pages[i]]));
    return { ...output, pages, pageKeys: keys };
  }

  /**
   * What a click at `x`/`y` (points, the SVG's `viewBox` units) on the
   * zero-based `page` of the last successful compile shows, or `null`.
   */
  jumpFromClick(page: number, x: number, y: number): Promise<Jump | null> {
    return this.core.jumpFromClick(page, x, y);
  }

  /**
   * Where the text at byte `offset` of the project file `path` (`/doc.typ`)
   * appears in the last successfully compiled document, whose source the
   * offset must point into. Empty when it doesn't appear.
   */
  jumpFromCursor(path: string, offset: number): Promise<PagePoint[]> {
    return this.core.jumpFromCursor(path, offset);
  }

  /** See `EngineCore.texts`. */
  texts(path: string, ranges: readonly (readonly [number, number])[]): Promise<RangeText[]> {
    return ranges.length ? this.core.texts(path, ranges) : Promise.resolve([]);
  }

  /**
   * Where each range is, for the editor's crops: `rects` as `regions` gives
   * them, and in `pages` the SVG to crop from for pages where the preview's
   * page won't do (a block in a call's body sits in the box the call draws;
   * the editor shows that box itself, so it is left out).
   */
  editorRegions(path: string, ranges: readonly (readonly [number, number])[], pad = 0): Promise<EditorRegions> {
    return ranges.length ? this.core.editorRegions(path, ranges, pad) : Promise.resolve({ rects: [], pages: [] });
  }

  /** See `EngineCore.regions`. */
  /**
   * Render one block without compiling the whole page: `main` includes
   * `path`, which holds `source` (the template preamble and the block); the
   * pages the byte range `start..end` of `source` landed on come back with
   * its areas (`rects` refer to page 0 of each). The last full compile is
   * left as it was. Empty when the block doesn't compile.
   */
  renderSnippet(main: string, path: string, source: string, start: number, end: number, pad = 0): Promise<SnippetPage[]> {
    return this.core.renderSnippet(main, path, source, start, end, pad);
  }

  /**
   * Lay the whole document out once more: `main` includes `path`, which
   * holds `source` (the document with a change, such as one column after
   * the template header), and each of `ranges` (into `source`) comes back
   * as `editorRegions` would give it in that layout, with every page a
   * rectangle is on in `pages`. Numbering matches the real layout. The last
   * full compile is left as it was. Empty rectangles when it doesn't compile.
   */
  layoutRegions(
    main: string,
    path: string,
    source: string,
    ranges: readonly (readonly [number, number])[],
    pad = 0,
  ): Promise<EditorRegions> {
    return ranges.length ? this.core.layoutRegions(main, path, source, ranges, pad) : Promise.resolve({ rects: [], pages: [] });
  }

  /**
   * The packages the last successful compile used and their files, for a
   * `.mycel` file: `files` paths are relative to the package's folder.
   * A package that isn't loaded as a package (one already bundled in the
   * project's `packages/` folder) comes with no files.
   */
  async usedPackages(): Promise<{ spec: string; files: { path: string; data: Uint8Array }[] }[]> {
    const specs = await this.core.usedPackages();
    return Promise.all(
      specs.map(async (spec) => {
        const paths = await this.core.packagePaths(spec);
        const files = await Promise.all(paths.map(async (path) => ({ path, data: await this.core.packageFile(spec, path) })));
        return {
          spec,
          files: files
            .filter((f): f is { path: string; data: Uint8Array } => f.data !== undefined)
            .map((f) => ({ path: f.path.replace(/^\//, ""), data: f.data })),
        };
      }),
    );
  }

  regions(path: string, ranges: readonly (readonly [number, number])[], pad = 0): Promise<PageRect[][]> {
    return ranges.length ? this.core.regions(path, ranges, pad) : Promise.resolve([]);
  }

  /** Serialize a block document to Typst (with block spans). */
  blocksToTypst(doc: BlockDoc): Promise<Serialized> {
    return this.core.blocksToTypst(doc);
  }

  /** See `highlightTypst`. */
  highlight(source: string, math = false): Promise<string> {
    return this.core.highlight(source, math);
  }

  /** Import Typst source as a block document. */
  typstToBlocks(source: string): Promise<BlockDoc> {
    return this.core.typstToBlocks(source);
  }

  /**
   * The functions the package `spec` exports, sorted by name. Fetches the
   * package (and packages it imports) first when they aren't loaded yet.
   */
  async packageFunctions(spec: string): Promise<FunctionInfo[]> {
    const found = await this.settle(() => this.core.packageFunctions(spec));
    unresolvedError(`package ${spec}`, found.requests);
    return found.functions;
  }

  /**
   * The plugin manifest (`[tool.mycel]`) of the package `spec`. Fetches the
   * package first when it isn't loaded. Rejects when it isn't a plugin.
   */
  async pluginManifest(spec: string): Promise<PluginManifest> {
    const { requests, ...manifest } = await this.settle(() => this.core.pluginManifest(spec));
    unresolvedError(`package ${spec}`, requests);
    return manifest;
  }

  /**
   * The starter of the template package `spec`: its entrypoint's source and
   * the template directory's other files, to copy into the project. Fetches
   * the package first when it isn't loaded yet.
   */
  /** A template's starter (`entrypoint` picks one of several, see `starters`), fetching the package first. */
  async templateStarter(spec: string, entrypoint?: string): Promise<TemplateStarter> {
    const found = await this.settle(() => this.core.templateStarter(spec, entrypoint));
    unresolvedError(`template ${spec}`, found.requests);
    const files = await Promise.all(
      found.files.map(async (path) => ({ path, data: await this.core.templateFile(spec, path) })),
    );
    return {
      entrypoint: found.entrypoint,
      source: found.source,
      files: files.flatMap((f) => (f.data ? [{ path: f.path, data: f.data }] : [])),
      starters: found.starters ?? [],
    };
  }

  pdf(): Promise<Uint8Array> {
    return this.core.pdf();
  }

  /**
   * The project compiled for Typst's HTML target, as one page. Experimental
   * in Typst: page setup and placement are ignored (listed as warnings), and
   * the markup may change between Typst versions.
   */
  html(): Promise<HtmlOutput> {
    return this.core.html();
  }

  /**
   * Compile, fetch everything requested, and recompile until nothing is
   * pending. `onPass` receives every intermediate result, so a preview can
   * show "loading" placeholders immediately and fill in as data arrives;
   * `last` is true for the result this returns. Requests still in that
   * result couldn't be resolved (see `settle`), so nothing more will arrive.
   */
  compileSettled(onPass?: (output: CompileOutput, last: boolean) => void): Promise<CompileOutput> {
    return this.settle(() => this.compile(), onPass);
  }

  /**
   * Run `step`, fetch what it requests and run it again, until it requests
   * nothing. Rounds continue while they bring requests not fetched before in
   * this loop; a round that only repeats fetched ones made no progress and
   * ends it, as does `MAX_SETTLE_ROUNDS`. The result's `requests` are the
   * ones left unresolved (empty when it settled).
   */
  private async settle<T extends { requests: Request[] }>(
    step: () => Promise<T>,
    onRound?: (result: T, last: boolean) => void,
  ): Promise<T> {
    const fetched = new Set<string>();
    let result = await step();
    for (let round = 1; ; round++) {
      const fresh = result.requests.filter((request) => !fetched.has(requestId(request)));
      const last = fresh.length === 0 || round >= MAX_SETTLE_ROUNDS;
      onRound?.(result, last);
      if (last) return result;
      for (const request of fresh) fetched.add(requestId(request));
      await Promise.all(fresh.map((request) => this.fetch(request)));
      result = await step();
    }
  }

  private fetch(request: Request): Promise<void> {
    const id = requestId(request);
    let pending = this.inFlight.get(id);
    if (!pending) {
      pending = this.resolve(request).finally(() => this.inFlight.delete(id));
      this.inFlight.set(id, pending);
    }
    return pending;
  }

  private async resolve(request: Request): Promise<void> {
    if (request.type === "package") {
      await this.core.addPackageArchive(request.spec, await this.fetcher.package(request.spec));
      return;
    }
    if (request.type === "font") {
      // A stand-in family: alias it, loading it from the store first if needed.
      const target = await this.fetcher.fontAlias?.(request.family).catch(() => undefined);
      if (target) {
        if ((await this.core.aliasFamily(request.family, target)) > 0) return;
        const files = await this.fetcher.font?.(target).catch(() => []);
        for (const data of files ?? []) await this.core.addFont(data);
        await this.core.aliasFamily(request.family, target);
        return;
      }
      // A store without the family (or a failing one) leaves the warning.
      const files = await this.fetcher.font?.(request.family).catch(() => []);
      for (const data of files ?? []) await this.core.addFont(data);
      return;
    }
    let response: ResourceResponse;
    try {
      response = await this.fetcher.resource(request.kind, request.descriptor);
    } catch (error) {
      response = { status: "error", message: String(error) };
    }
    await this.core.resolveResource(request.kind, request.key, response);
  }
}

/** Throw when a settle loop for `what` ended with `requests` left unresolved. */
function unresolvedError(what: string, requests: Request[]): void {
  if (requests.length) throw new Error(`${what}: couldn't load ${requests.map(describeRequest).join(", ")}`);
}

/** The parts of the Cache API that `cachedPackages` uses (the browser's `caches`). */
export interface PackageCacheStorage {
  open(name: string): Promise<{
    match(request: string): Promise<{ arrayBuffer(): Promise<ArrayBuffer> } | undefined>;
    put(request: string, response: Response): Promise<void>;
  }>;
}

/**
 * Wrap a fetcher so `@preview` packages are kept in the Cache API: Universe
 * never changes a published version, so a cached archive is used as is.
 * Other namespaces (local or private packages) and resources always go to
 * `inner`. Without Cache API support (`storage` missing) it is `inner`.
 */
export function cachedPackages(
  inner: Fetcher,
  storage: PackageCacheStorage | undefined = globalThis.caches,
  cacheName = "mycel-packages-v1",
): Fetcher {
  if (!storage) return inner;
  return {
    ...inner,
    async package(spec) {
      if (!spec.startsWith("@preview/")) return inner.package(spec);
      const key = universeUrl(spec);
      // Storage can be unavailable (private mode, quota); fall back to the network.
      const cache = await storage.open(cacheName).catch(() => undefined);
      const hit = await cache?.match(key).catch(() => undefined);
      if (hit) return new Uint8Array(await hit.arrayBuffer());
      const archive = await inner.package(spec);
      await cache
        ?.put(key, new Response(archive.slice(), { headers: { "content-type": "application/gzip" } }))
        .catch(() => {});
      return archive;
    },
    resource: (kind, descriptor) => inner.resource(kind, descriptor),
  };
}

/**
 * Add a self-hosted font store to a fetcher: `base` serves `index.json`
 * (`{ "<lowercase family>": ["file.otf", ...] }`) and the files next to it.
 * A family whose value is a string instead (`"times new roman": "tex gyre
 * termes"`) is an alias: that family's faces stand in for it.
 * The app serves one at `/fonts/store/` (`bun run fonts`); later the Mycel
 * server will.
 */
export function withFontStore(inner: Fetcher, base: string): Fetcher {
  const root = base.endsWith("/") ? base : `${base}/`;
  type Index = Record<string, string[] | string>;
  let index: Promise<Index> | undefined;
  // No store (or no index) means no extra fonts, not an error.
  const load = (): Promise<Index> =>
    (index ??= fetch(`${root}index.json`)
      .then((r): Promise<Index> | Index => (r.ok ? r.json() : {}))
      .catch((): Index => ({})));
  return {
    ...inner,
    async fontAlias(family) {
      const entry = (await load())[family.toLowerCase()];
      return typeof entry === "string" ? entry.toLowerCase() : undefined;
    },
    async font(family) {
      const entry = (await load())[family.toLowerCase()];
      const files = Array.isArray(entry) ? entry : [];
      return Promise.all(
        files.map(async (file) => {
          const response = await fetch(`${root}${encodeURIComponent(file)}`);
          if (!response.ok) throw new Error(`font ${file}: HTTP ${response.status}`);
          return new Uint8Array(await response.arrayBuffer());
        }),
      );
    },
  };
}

/** `@mycel/<name>:<version>` for one of Mycel's plugins (not the built-in `@mycel/sdk`), else `undefined`. */
function catalogPlugin(spec: string): { name: string; version: string } | undefined {
  const match = /^@mycel\/([^/:]+):([^/]+)$/.exec(spec);
  return match && match[1] !== "sdk" ? { name: match[1], version: match[2] } : undefined;
}

/**
 * Add Mycel's plugin catalog to a fetcher: `@mycel/<name>:<version>`
 * packages (other than `@mycel/sdk`, which the engine has built in) come
 * from `base`, which serves `<name>-<version>.tar.gz` and an `index.json`
 * listing them (`catalogPlugins`). The app serves one at `/plugins/`.
 */
export function withPluginCatalog(inner: Fetcher, base: string): Fetcher {
  const root = base.endsWith("/") ? base : `${base}/`;
  return {
    ...inner,
    async package(spec) {
      const plugin = catalogPlugin(spec);
      if (!plugin) return inner.package(spec);
      const url = `${root}${encodeURIComponent(plugin.name)}-${encodeURIComponent(plugin.version)}.tar.gz`;
      let response: Response;
      try {
        response = await fetchWithRetry(url);
      } catch (error) {
        throw new Error(`plugin ${spec} couldn't be loaded: ${String(error)}`);
      }
      if (response.status === 404) throw new Error(`${spec} isn't one of the plugins that come with Mycel`);
      if (!response.ok) throw new Error(`plugin ${spec}: HTTP ${response.status}`);
      return new Uint8Array(await response.arrayBuffer());
    },
  };
}

/** The plugins in the catalog at `base` (see `withPluginCatalog`); none when it has no index. */
export async function catalogPlugins(base: string): Promise<string[]> {
  const root = base.endsWith("/") ? base : `${base}/`;
  try {
    const response = await fetch(`${root}index.json`);
    if (!response.ok) return [];
    const index = (await response.json()) as { plugins?: unknown };
    return Array.isArray(index.plugins) ? index.plugins.filter((s): s is string => typeof s === "string" && !!catalogPlugin(s)) : [];
  } catch {
    return [];
  }
}

/**
 * Only lets `http` resources (`request()` in `@mycel/sdk`) reach the hosts
 * `allowed` accepts. Any other host gets an error response naming it, and
 * `onBlocked` hears about it (once per host until it is allowed), so the app
 * can ask the user. Other fetches pass through.
 *
 * Typst can't tell which package made a request, so a host granted to one
 * plugin is open to every document in the workspace.
 */
export function withHostAllowlist(
  inner: Fetcher,
  allowed: (host: string) => boolean,
  onBlocked: (host: string) => void,
): Fetcher {
  const reported = new Set<string>();
  return {
    ...inner,
    async resource(kind, descriptor) {
      if (kind === "http" || kind === "http-body") {
        let host: string;
        try {
          host = new URL(String(descriptor.url)).hostname.toLowerCase();
        } catch {
          return { status: "error", message: `not a URL: ${String(descriptor.url)}` };
        }
        if (!allowed(host)) {
          if (!reported.has(host)) {
            reported.add(host);
            onBlocked(host);
          }
          return { status: "error", message: `${host} isn't allowed in this workspace` };
        }
        reported.delete(host);
      }
      return inner.resource(kind, descriptor);
    },
  };
}

/**
 * `fetch` with a few retries for network failures. A resource that failed to
 * load stays in the engine's cache until the app restarts, so a startup
 * hiccup (the network isn't ready yet) or a dropped connection shouldn't be
 * final. Only idempotent methods are retried.
 */
async function fetchWithRetry(
  url: string,
  init: RequestInit = {},
  delays = [250, 750, 1500],
): Promise<Response> {
  const method = String(init.method ?? "GET").toUpperCase();
  const retryable = method === "GET" || method === "HEAD";
  for (let attempt = 0; ; attempt++) {
    try {
      return await fetch(url, init);
    } catch (error) {
      const aborted = (error as { name?: string } | null)?.name === "AbortError";
      if (!retryable || aborted || attempt >= delays.length) throw error;
      await new Promise((resolve) => setTimeout(resolve, delays[attempt]));
    }
  }
}

/** A fetcher that talks to Typst Universe and the network directly (the desktop app's fetcher). */
export const directFetcher: Fetcher = {
  async package(spec) {
    // `@local` packages come from the workspace's library, never the network.
    if (spec.startsWith("@local/")) {
      throw new Error(`${spec} isn't in My templates on this device; upload it under New from template`);
    }
    let response: Response;
    try {
      response = await fetchWithRetry(universeUrl(spec));
    } catch (error) {
      // A network failure, most often being offline with the package not cached yet.
      const offline = globalThis.navigator?.onLine === false;
      throw new Error(
        offline
          ? `package ${spec} isn't downloaded on this device yet, and you're offline`
          : `package ${spec} couldn't be downloaded: ${String(error)}`,
      );
    }
    if (!response.ok) throw new Error(`package ${spec}: HTTP ${response.status}`);
    return new Uint8Array(await response.arrayBuffer());
  },
  async resource(kind, descriptor) {
    if (kind !== "http") return { status: "error", message: `unsupported resource kind: ${kind}` };
    const url = String(descriptor.url);
    let response: Response;
    try {
      response = await fetchWithRetry(url, {
        method: String(descriptor.method ?? "GET"),
        headers: (descriptor.headers ?? {}) as Record<string, string>,
        // A document's request never carries the user's cookies, even to the
        // app's own origin (which, framed in OpenCloud, is OpenCloud's).
        credentials: "omit",
      });
    } catch (error) {
      const reason = error instanceof Error ? error.message : String(error);
      throw new Error(`couldn't fetch ${url}: ${reason}`);
    }
    return {
      status: "ok",
      code: response.status,
      contentType: response.headers.get("content-type") ?? "",
      body: new Uint8Array(await response.arrayBuffer()),
    };
  },
};
