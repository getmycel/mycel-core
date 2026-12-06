/**
 * `@mycel/store`: local, offline-first storage of a workspace's pages.
 *
 * Every page is a Yjs document (the CRDT is the source of truth; `.typ` is
 * derived), persisted through a `DocStorage`: IndexedDB in the browser, an
 * in-memory map in tests. A separate index document lists the pages. Sync
 * with the Mycel server will later attach a provider to the same documents.
 */
import { IndexeddbPersistence } from "y-indexeddb";
import * as Y from "yjs";

import type { AssetStore } from "./assets";
import type { Source } from "./sources";

export * from "./assets";
export * from "./sources";
export * from "./workspaces";

/**
 * A link to another page of the workspace, as a link mark's `href`. Plain
 * `typst` compiles it as an ordinary link (`#link("mycel://page/<id>")[..]`).
 * `@mycel/editor` uses the same prefix.
 */
export const PAGE_LINK_PREFIX = "mycel://page/";

/** The page id a link points at, if `href` is a page link. */
export function pageLinkTarget(href: unknown): string | undefined {
  if (typeof href !== "string" || !href.startsWith(PAGE_LINK_PREFIX)) return undefined;
  const id = href.slice(PAGE_LINK_PREFIX.length).split(/[?#]/)[0];
  return id || undefined;
}

/** The pages a page's content links to (sorted, each once), from its Yjs fragment. */
export function pageLinksIn(fragment: Y.XmlFragment): string[] {
  const found = new Set<string>();
  const walk = (node: Y.XmlFragment | Y.XmlElement) => {
    for (const child of node.toArray()) {
      if (child instanceof Y.XmlText) {
        for (const op of child.toDelta() as { attributes?: { link?: { href?: unknown } } }[]) {
          const id = pageLinkTarget(op.attributes?.link?.href);
          if (id) found.add(id);
        }
      } else if (child instanceof Y.XmlElement) {
        walk(child);
      }
    }
  };
  walk(fragment);
  return [...found].sort();
}

/** How long after an edit a page's links are indexed (they're also indexed on close). */
const LINK_INDEX_DELAY = 400;

/** Where Yjs documents are kept between sessions. */
export interface DocStorage {
  /**
   * Load `name` into `doc` and keep saving its updates; resolves once loaded.
   * `close` stops saving and resolves once the storage has let go.
   */
  open(name: string, doc: Y.Doc): Promise<{ close(): Promise<void> }>;
  /** Forget the stored document `name`. */
  remove(name: string): Promise<void>;
}

/** Documents in IndexedDB (one database per document, via y-indexeddb). */
export function indexedDbStorage(): DocStorage {
  return {
    async open(name, doc) {
      const persistence = new IndexeddbPersistence(name, doc);
      await persistence.whenSynced;
      return { close: () => persistence.destroy() };
    },
    remove(name) {
      // Close the document first (`close`): an open connection blocks the
      // deletion until it goes away.
      return new Promise((resolve, reject) => {
        const request = indexedDB.deleteDatabase(name);
        request.onsuccess = () => resolve();
        request.onerror = () => reject(request.error);
      });
    },
  };
}

/**
 * Read IndexedDB document `name` (as `indexedDbStorage` keeps it) as one Yjs
 * update; `undefined` when there is none. For copying a workspace elsewhere.
 */
export async function readIndexedDbDoc(name: string): Promise<Uint8Array | undefined> {
  const doc = new Y.Doc();
  const persistence = new IndexeddbPersistence(name, doc);
  await persistence.whenSynced;
  const empty = doc.store.clients.size === 0;
  const update = Y.encodeStateAsUpdate(doc);
  await persistence.destroy();
  doc.destroy();
  return empty ? undefined : update;
}

/** Documents kept in memory as Yjs updates, for tests and previews. */
export function memoryStorage(): DocStorage & { names(): string[] } {
  const stored = new Map<string, Uint8Array[]>();
  return {
    names: () => [...stored.keys()],
    async open(name, doc) {
      const updates = stored.get(name) ?? [];
      stored.set(name, updates);
      for (const update of updates) Y.applyUpdate(doc, update);
      const save = (update: Uint8Array) => updates.push(update);
      doc.on("update", save);
      return { close: async () => doc.off("update", save) };
    },
    async remove(name) {
      stored.delete(name);
    },
  };
}

/** A page (a document) or a folder (a container without content). */
export type NodeKind = "page" | "folder";

/** A page or folder in the workspace index; both can hold children. */
export interface PageMeta {
  id: string;
  kind: NodeKind;
  /** The containing page or folder; `null` at the top level. */
  parentId: string | null;
  /** Position among its siblings (ascending; fractional so moves touch one item). */
  order: number;
  starred: boolean;
  title: string;
  /** `manual` once the user renamed the page; `auto` titles follow the document. */
  titleSource: "auto" | "manual";
  /**
   * The file on disk this page is the working copy of (a `.mycel` or `.typ`
   * opened in the desktop app), or `null` for a page that lives in the
   * workspace. File pages aren't part of the page tree: they are listed as
   * open files, and closing one never touches the file.
   */
  file: string | null;
  /** Milliseconds since the epoch. */
  createdAt: number;
  updatedAt: number;
}

/** An open page: its Yjs document and the parts the editor binds to. */
export interface OpenPage {
  id: string;
  doc: Y.Doc;
  /** The block content (ProseMirror via y-tiptap, field `default`). */
  fragment: Y.XmlFragment;
  /** Document attributes ProseMirror's Yjs binding doesn't carry, e.g. `template`. */
  attrs: Y.Map<unknown>;
  /**
   * The page's binary project files (images, fonts, large data): path
   * relative to the document (e.g. `assets/photo.png`) → asset key in the
   * workspace's `AssetStore`.
   */
  files: Y.Map<string>;
  /**
   * The page's editable text files (included `.typ` chapters, `.bib`, data
   * files): path relative to the document → its text, or its blocks for a
   * `.typ` chapter opened in the block editor (see `Source`). A path is in
   * `files` or here, never both (see `sourceText`).
   */
  sources: Y.Map<Source>;
  /** Stop saving and release the document; resolves once storage let go. */
  close(): Promise<void>;
}

/**
 * A Typst package in the workspace's library ("My templates"), usable as
 * `@local/name:version` in every page. Its files are one `.tar.gz` asset,
 * the form the engine loads packages in.
 */
export interface LibraryPackage {
  /** `@local/name:version`. */
  spec: string;
  name: string;
  version: string;
  description: string;
  /** Asset key of the package's `.tar.gz`. */
  archive: string;
  /** Asset key of the template thumbnail, if the package has one. */
  thumbnail: string | null;
  /** Whether it has a `[template]` section, so a page can start from it. */
  isTemplate: boolean;
  /** Milliseconds since the epoch. */
  addedAt: number;
}

/** A font file in the workspace's library, loaded for every page. */
export interface LibraryFont {
  /** Asset key of the font file. */
  key: string;
  /** The file name it was added as, e.g. `Aptos-Bold.ttf`. */
  fileName: string;
  addedAt: number;
}

/** A slash command an installed plugin adds (from its `[tool.mycel]` manifest). */
export interface PluginCommandInfo {
  name: string;
  label: string;
  description: string | null;
  /** The package function it inserts a call to. */
  call: string;
  args: { name: string; type: string; positional: boolean; placeholder: string | null }[];
}

/**
 * A plugin the user installed in the workspace (built-in plugins aren't
 * listed): a Typst package with a `[tool.mycel]` manifest, from Universe
 * (`@preview/…`) or the library (`@local/…`). Its manifest is kept here, so
 * the slash menu and the fetch allowlist work without fetching it again.
 */
export interface InstalledPlugin {
  spec: string;
  description: string | null;
  /** Hosts the user granted it at install time (its `permissions.http`). */
  hosts: string[];
  commands: PluginCommandInfo[];
  /** Milliseconds since the epoch. */
  installedAt: number;
}


/** Index entries written before folders existed lack the tree fields. */
function normalize(meta: Partial<PageMeta> & { id: string }): PageMeta {
  return {
    kind: "page",
    parentId: null,
    order: meta.createdAt ?? 0,
    starred: false,
    title: "Untitled",
    titleSource: "auto",
    file: null,
    createdAt: 0,
    updatedAt: 0,
    ...meta,
  };
}
/** A workspace's settings, kept in its index (so they will sync with it). */
export interface WorkspaceSettings {
  /**
   * How the editor's text looks: `"template"` follows the page's template
   * (its body font, its heading styles), `"mycel"` always uses Mycel's own
   * look. Headings keep the numbers the template gives them either way.
   */
  editorLook: "template" | "mycel";
}

/** The storage names of a workspace whose names start with `prefix` (`""` for the first one). */
const indexName = (prefix: string) => `${prefix}mycel-index`;
const pageName = (prefix: string, id: string) => `${prefix}mycel-page-${id}`;

/** The local workspace: the page index plus access to each page's document. */
export class Workspace {
  private constructor(
    private readonly storage: DocStorage,
    private readonly index: Y.Doc,
    private readonly pages: Y.Map<PageMeta>,
    /**
     * Page id → the asset keys its `files` map refers to, kept up to date
     * while the page is open, so `collectAssets` needn't load every page.
     * Pages last opened before this existed have no entry yet.
     */
    private readonly assetRefs: Y.Map<string[]>,
    /**
     * Page id → the pages its content links to, kept up to date while the
     * page is open (for "linked from"). Pages not opened since this existed
     * have no entry until `indexLinks`.
     */
    private readonly pageLinks: Y.Map<string[]>,
    /** `@local/name:version` → the package (see `LibraryPackage`). */
    private readonly library: Y.Map<LibraryPackage>,
    /** Font asset key → the font (see `LibraryFont`). */
    private readonly fontLibrary: Y.Map<LibraryFont>,
    /** Package spec → an installed plugin (see `InstalledPlugin`). */
    private readonly pluginList: Y.Map<InstalledPlugin>,
    /** Host → when the user allowed documents to fetch from it. */
    private readonly hostList: Y.Map<number>,
    /** The workspace's settings (see `WorkspaceSettings`). */
    private readonly settingList: Y.Map<unknown>,
    private readonly closeIndex: () => Promise<void>,
    private readonly now: () => number,
    /** What the workspace's storage names start with (see `WorkspaceEntry.prefix`). */
    private readonly prefix: string,
  ) {}

  /**
   * Open the workspace kept in `storage` under names starting with `prefix`
   * (`WorkspaceEntry.prefix`; `""`, the default, is the first workspace,
   * whose names have no prefix).
   */
  static async open(storage: DocStorage, now: () => number = Date.now, prefix = ""): Promise<Workspace> {
    const index = new Y.Doc();
    const { close } = await storage.open(indexName(prefix), index);
    return new Workspace(
      storage,
      index,
      index.getMap<PageMeta>("pages"),
      index.getMap<string[]>("assetRefs"),
      index.getMap<string[]>("pageLinks"),
      index.getMap<LibraryPackage>("library"),
      index.getMap<LibraryFont>("fonts"),
      index.getMap<InstalledPlugin>("plugins"),
      index.getMap<number>("allowedHosts"),
      index.getMap<unknown>("settings"),
      close,
      now,
      prefix,
    );
  }

  /** The workspace's settings, defaults filled in. */
  settings(): WorkspaceSettings {
    const look = this.settingList.get("editorLook");
    return { editorLook: look === "mycel" ? "mycel" : "template" };
  }

  /** Change one setting. */
  setSetting<K extends keyof WorkspaceSettings>(key: K, value: WorkspaceSettings[K]): void {
    this.settingList.set(key, value);
  }

  /** Call `listener` when a setting changes; returns the unsubscribe. */
  observeSettings(listener: () => void): () => void {
    const handler = () => listener();
    this.settingList.observe(handler);
    return () => this.settingList.unobserve(handler);
  }

  /** Every page and folder, most recently updated first. */
  list(): PageMeta[] {
    return [...this.pages.values()]
      .map(normalize)
      .sort((a, b) => b.updatedAt - a.updatedAt || a.id.localeCompare(b.id));
  }

  get(id: string): PageMeta | undefined {
    const meta = this.pages.get(id);
    return meta && normalize(meta);
  }

  /** The children of `parentId` (`null`: the top level), in order; open files aren't in the tree. */
  children(parentId: string | null): PageMeta[] {
    return this.list()
      .filter((p) => p.parentId === parentId && !p.file)
      .sort((a, b) => a.order - b.order || a.createdAt - b.createdAt);
  }

  /** The workspace pages (not folders, not open files) edited most recently. */
  recent(limit = 5): PageMeta[] {
    return this.list()
      .filter((p) => p.kind === "page" && !p.file)
      .slice(0, limit);
  }

  /** Starred pages and folders, in tree order of their titles. */
  starred(): PageMeta[] {
    return this.list()
      .filter((p) => p.starred && !p.file)
      .sort((a, b) => a.title.localeCompare(b.title));
  }

  /** The containers of `id`, outermost first (for breadcrumbs). */
  ancestors(id: string): PageMeta[] {
    const path: PageMeta[] = [];
    const seen = new Set<string>();
    let parent = this.get(id)?.parentId ?? null;
    while (parent && !seen.has(parent)) {
      seen.add(parent);
      const meta = this.get(parent);
      if (!meta) break;
      path.unshift(meta);
      parent = meta.parentId;
    }
    return path;
  }

  /** Whether `id` is `ancestor` or lies inside it. */
  isWithin(id: string, ancestor: string): boolean {
    return id === ancestor || this.ancestors(id).some((p) => p.id === ancestor);
  }

  /** Call `listener` whenever the page list or the links between pages change; returns an unsubscribe function. */
  observe(listener: () => void): () => void {
    const handler = () => listener();
    this.pages.observe(handler);
    this.pageLinks.observe(handler);
    return () => {
      this.pages.unobserve(handler);
      this.pageLinks.unobserve(handler);
    };
  }

  /** The existing pages `id` links to, as last indexed. */
  linksFrom(id: string): PageMeta[] {
    return (this.pageLinks.get(id) ?? []).flatMap((target) => {
      const meta = this.get(target);
      return meta ? [meta] : [];
    });
  }

  /** The pages whose content links to `id` (not `id` itself), by title. */
  linkedFrom(id: string): PageMeta[] {
    const from: PageMeta[] = [];
    for (const [source, targets] of this.pageLinks) {
      if (source === id || !targets.includes(id)) continue;
      const meta = this.get(source);
      if (meta?.kind === "page") from.push(meta);
    }
    return from.sort((a, b) => a.title.localeCompare(b.title) || a.id.localeCompare(b.id));
  }

  /**
   * Index the links of pages that have no entry yet (not opened since links
   * were indexed) by loading each once. Returns how many were loaded.
   */
  async indexLinks(): Promise<number> {
    let loaded = 0;
    for (const meta of this.list()) {
      if (meta.kind !== "page" || this.pageLinks.has(meta.id) || !this.pages.has(meta.id)) continue;
      await (await this.openPage(meta.id)).close();
      loaded++;
    }
    return loaded;
  }

  /** The library's packages, by name then newest version first. */
  packages(): LibraryPackage[] {
    return [...this.library.values()].sort(
      (a, b) => a.name.localeCompare(b.name) || b.version.localeCompare(a.version, undefined, { numeric: true }),
    );
  }

  /** Add a package to the library, replacing one with the same spec. */
  addPackage(pkg: Omit<LibraryPackage, "addedAt">): LibraryPackage {
    const entry = { ...pkg, addedAt: this.now() };
    this.library.set(pkg.spec, entry);
    return entry;
  }

  /** Remove a package from the library (its bytes go with the next `collectAssets`). */
  removePackage(spec: string): void {
    this.library.delete(spec);
  }

  /** The library's fonts, by file name. */
  fonts(): LibraryFont[] {
    return [...this.fontLibrary.values()].sort((a, b) => a.fileName.localeCompare(b.fileName));
  }

  /** Add a font to the library (a font already there keeps its first name). */
  addFont(key: string, fileName: string): LibraryFont {
    const known = this.fontLibrary.get(key);
    if (known) return known;
    const entry = { key, fileName, addedAt: this.now() };
    this.fontLibrary.set(key, entry);
    return entry;
  }

  /** Remove a font from the library. */
  removeFont(key: string): void {
    this.fontLibrary.delete(key);
  }

  /** The installed plugins, by spec. */
  plugins(): InstalledPlugin[] {
    return [...this.pluginList.values()].sort((a, b) => a.spec.localeCompare(b.spec));
  }

  /** Install a plugin with the hosts the user approved, replacing one with the same spec. */
  installPlugin(plugin: Omit<InstalledPlugin, "installedAt">): InstalledPlugin {
    const entry = { ...plugin, hosts: plugin.hosts.map((h) => h.toLowerCase()), installedAt: this.now() };
    this.pluginList.set(plugin.spec, entry);
    return entry;
  }

  /** Uninstall a plugin: its commands and hosts go (documents using it then fetch nothing new from them). */
  removePlugin(spec: string): void {
    this.pluginList.delete(spec);
  }

  /** Hosts the user allowed documents in this workspace to fetch from (besides plugins' hosts). */
  allowedHosts(): string[] {
    return [...this.hostList.keys()].sort();
  }

  /** Allow documents to fetch from `host`. */
  allowHost(host: string): void {
    this.hostList.set(host.toLowerCase(), this.now());
  }

  /** Withdraw an allowance given with `allowHost`. */
  forgetHost(host: string): void {
    this.hostList.delete(host.toLowerCase());
  }

  /** Call `listener` whenever plugins or allowed hosts change; returns an unsubscribe function. */
  observePermissions(listener: () => void): () => void {
    const handler = () => listener();
    this.pluginList.observe(handler);
    this.hostList.observe(handler);
    return () => {
      this.pluginList.unobserve(handler);
      this.hostList.unobserve(handler);
    };
  }

  /** Call `listener` whenever the library's packages or fonts change; returns an unsubscribe function. */
  observeLibrary(listener: () => void): () => void {
    const handler = () => listener();
    this.library.observe(handler);
    this.fontLibrary.observe(handler);
    return () => {
      this.library.unobserve(handler);
      this.fontLibrary.unobserve(handler);
    };
  }

  /** Add an empty page (or folder) at the end of `parentId`'s children; returns its id. */
  create(title = "Untitled", { parentId = null, kind = "page" }: { parentId?: string | null; kind?: NodeKind } = {}): string {
    const id = crypto.randomUUID();
    const at = this.now();
    const siblings = this.children(parentId);
    const order = (siblings.at(-1)?.order ?? 0) + 1;
    // A folder's name is always the user's; pages start with titles from content.
    const titleSource = kind === "folder" ? "manual" : "auto";
    this.pages.set(id, { id, kind, parentId, order, starred: false, title, titleSource, file: null, createdAt: at, updatedAt: at });
    return id;
  }

  /** Add a folder; returns its id. */
  createFolder(title = "New folder", parentId: string | null = null): string {
    return this.create(title, { parentId, kind: "folder" });
  }

  /**
   * Move `id` into `parentId`, before `beforeId` (a child of `parentId`) or at
   * the end. Moving an item into itself or its own descendants is refused.
   * Returns whether it moved.
   */
  move(id: string, parentId: string | null, beforeId?: string): boolean {
    const meta = this.get(id);
    if (!meta || (parentId && this.isWithin(parentId, id))) return false;
    const siblings = this.children(parentId).filter((p) => p.id !== id);
    const index = beforeId ? siblings.findIndex((p) => p.id === beforeId) : -1;
    let order: number;
    if (index < 0) order = (siblings.at(-1)?.order ?? 0) + 1;
    else if (index === 0) order = siblings[0].order - 1;
    else order = (siblings[index - 1].order + siblings[index].order) / 2;
    this.pages.set(id, { ...meta, parentId, order });
    return true;
  }

  /** The pages that are working copies of files on disk, by file name. */
  openFiles(): PageMeta[] {
    const name = (p: PageMeta) => (p.file ?? "").slice((p.file ?? "").lastIndexOf("/") + 1);
    return this.list()
      .filter((p) => p.file)
      .sort((a, b) => name(a).localeCompare(name(b)));
  }

  /** Make a page the working copy of the file at `path` (it leaves the tree), or a workspace page again (`null`). */
  setFile(id: string, path: string | null): void {
    const meta = this.get(id);
    if (meta && meta.file !== path) this.pages.set(id, { ...meta, file: path });
  }

  setStarred(id: string, starred: boolean): void {
    const meta = this.get(id);
    if (meta) this.pages.set(id, { ...meta, starred });
  }

  /** Give a page a title of the user's choosing; it no longer follows the document. */
  rename(id: string, title: string): void {
    const page = this.get(id);
    if (page) this.pages.set(id, { ...page, title, titleSource: "manual", updatedAt: this.now() });
  }

  /**
   * Let a page's title follow its content again (after a rename), starting
   * with `autoTitle` when given. Folders keep their names.
   */
  followContent(id: string, autoTitle?: string): void {
    const page = this.get(id);
    if (!page || page.kind === "folder") return;
    this.pages.set(id, { ...page, titleSource: "auto", title: autoTitle || "Untitled", updatedAt: this.now() });
  }

  /**
   * Note that a page changed; `autoTitle` (from its content) replaces the
   * title unless the user renamed the page.
   */
  touch(id: string, autoTitle?: string): void {
    const page = this.get(id);
    if (!page) return;
    const title = page.titleSource === "auto" && autoTitle ? autoTitle : page.title;
    this.pages.set(id, { ...page, title, updatedAt: this.now() });
  }

  /** Every item inside `id`, depth first (not `id` itself). */
  descendants(id: string): PageMeta[] {
    return this.children(id).flatMap((child) => [child, ...this.descendants(child.id)]);
  }

  /**
   * Delete a page or folder with everything inside it, and the stored
   * documents of those pages. Close open pages among them first.
   */
  async remove(id: string): Promise<void> {
    const gone = [this.get(id), ...this.descendants(id)].filter((p): p is PageMeta => !!p);
    this.index.transact(() => {
      for (const p of gone) {
        this.pages.delete(p.id);
        this.assetRefs.delete(p.id);
        this.pageLinks.delete(p.id);
      }
    });
    for (const p of gone) if (p.kind === "page") await this.storage.remove(pageName(this.prefix, p.id));
  }

  /**
   * Delete every stored document of the workspace under `prefix`: its pages
   * and its index. It must not be open. Assets are shared between
   * workspaces, so they stay for `collectAssets` to sort out.
   */
  static async erase(storage: DocStorage, prefix: string): Promise<void> {
    const ws = await Workspace.open(storage, Date.now, prefix);
    const pages = ws.list().filter((p) => p.kind === "page");
    await ws.close();
    for (const p of pages) await storage.remove(pageName(prefix, p.id));
    await storage.remove(indexName(prefix));
  }

  /** Load a page's document; close it when switching away. */
  async openPage(id: string): Promise<OpenPage> {
    const doc = new Y.Doc();
    const { close } = await this.storage.open(pageName(this.prefix, id), doc);
    const files = doc.getMap<string>("files");
    const record = () => this.recordAssets(id, files);
    record();
    files.observe(record);
    const fragment = doc.getXmlFragment("default");
    // Links are indexed a moment after edits stop: scanning a long page on every keystroke isn't free.
    let linkTimer: ReturnType<typeof setTimeout> | undefined;
    const recordLinks = () => {
      clearTimeout(linkTimer);
      linkTimer = undefined;
      this.recordLinks(id, fragment);
    };
    const linksChanged = () => {
      clearTimeout(linkTimer);
      linkTimer = setTimeout(recordLinks, LINK_INDEX_DELAY);
    };
    recordLinks();
    fragment.observeDeep(linksChanged);
    return {
      id,
      doc,
      fragment,
      attrs: doc.getMap("attrs"),
      files,
      sources: doc.getMap<Source>("sources"),
      close: async () => {
        files.unobserve(record);
        fragment.unobserveDeep(linksChanged);
        if (linkTimer !== undefined) recordLinks();
        await close();
        doc.destroy();
      },
    };
  }

  /** Note which asset keys page `id`'s files refer to (if it still exists). */
  private recordAssets(id: string, files: Y.Map<string>) {
    if (this.pages.get(id)?.kind !== "page") return;
    const keys = [...new Set(files.values())].sort();
    const known = this.assetRefs.get(id);
    if (known && known.length === keys.length && known.every((key, i) => key === keys[i])) return;
    this.assetRefs.set(id, keys);
  }

  /** Note which pages page `id` links to (if it still exists). */
  private recordLinks(id: string, fragment: Y.XmlFragment) {
    if (this.pages.get(id)?.kind !== "page") return;
    const targets = pageLinksIn(fragment);
    const known = this.pageLinks.get(id);
    if (known && known.length === targets.length && known.every((target, i) => target === targets[i])) return;
    this.pageLinks.set(id, targets);
  }

  /**
   * Every asset key some page's files or the library refer to. Pages without a recorded
   * entry (last opened before entries existed) are loaded once to make one.
   */
  async usedAssets(): Promise<Set<string>> {
    for (const meta of this.list()) {
      if (meta.kind !== "page" || this.assetRefs.has(meta.id)) continue;
      await (await this.openPage(meta.id)).close();
    }
    const used = new Set<string>();
    for (const [id, keys] of this.assetRefs) {
      if (this.pages.get(id)?.kind === "page") for (const key of keys) used.add(key);
    }
    for (const pkg of this.library.values()) {
      used.add(pkg.archive);
      if (pkg.thumbnail) used.add(pkg.thumbnail);
    }
    for (const font of this.fontLibrary.values()) used.add(font.key);
    return used;
  }

  /**
   * Delete the bytes in `assets` that no page refers to any more, except
   * `keep` (files stored but not yet put in a page's map). Returns how many
   * were deleted.
   */
  async collectAssets(assets: AssetStore, keep: Iterable<string> = []): Promise<number> {
    const used = await this.usedAssets();
    for (const key of keep) used.add(key);
    let deleted = 0;
    for (const key of await assets.keys()) {
      if (used.has(key)) continue;
      await assets.delete(key);
      deleted++;
    }
    return deleted;
  }

  async close(): Promise<void> {
    await this.closeIndex();
    this.index.destroy();
  }
}
