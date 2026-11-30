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

/** A page in the workspace index. */
export interface PageMeta {
  id: string;
  title: string;
  /** `manual` once the user renamed the page; `auto` titles follow the document. */
  titleSource: "auto" | "manual";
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
  /** Stop saving and release the document; resolves once storage let go. */
  close(): Promise<void>;
}

const INDEX = "mycel-index";
const pageName = (id: string) => `mycel-page-${id}`;

/** The local workspace: the page index plus access to each page's document. */
export class Workspace {
  private constructor(
    private readonly storage: DocStorage,
    private readonly index: Y.Doc,
    private readonly pages: Y.Map<PageMeta>,
    private readonly closeIndex: () => Promise<void>,
    private readonly now: () => number,
  ) {}

  /** Open the workspace kept in `storage`. */
  static async open(storage: DocStorage, now: () => number = Date.now): Promise<Workspace> {
    const index = new Y.Doc();
    const { close } = await storage.open(INDEX, index);
    return new Workspace(storage, index, index.getMap<PageMeta>("pages"), close, now);
  }

  /** The pages, most recently updated first. */
  list(): PageMeta[] {
    return [...this.pages.values()].sort((a, b) => b.updatedAt - a.updatedAt || a.id.localeCompare(b.id));
  }

  get(id: string): PageMeta | undefined {
    return this.pages.get(id);
  }

  /** Call `listener` whenever the page list changes; returns an unsubscribe function. */
  observe(listener: () => void): () => void {
    const handler = () => listener();
    this.pages.observe(handler);
    return () => this.pages.unobserve(handler);
  }

  /** Add an empty page and return its id. */
  create(title = "Untitled"): string {
    const id = crypto.randomUUID();
    const at = this.now();
    this.pages.set(id, { id, title, titleSource: "auto", createdAt: at, updatedAt: at });
    return id;
  }

  /** Give a page a title of the user's choosing; it no longer follows the document. */
  rename(id: string, title: string): void {
    const page = this.pages.get(id);
    if (page) this.pages.set(id, { ...page, title, titleSource: "manual", updatedAt: this.now() });
  }

  /**
   * Note that a page changed; `autoTitle` (from its content) replaces the
   * title unless the user renamed the page.
   */
  touch(id: string, autoTitle?: string): void {
    const page = this.pages.get(id);
    if (!page) return;
    const title = page.titleSource === "auto" && autoTitle ? autoTitle : page.title;
    this.pages.set(id, { ...page, title, updatedAt: this.now() });
  }

  /** Delete a page and its stored document. */
  async remove(id: string): Promise<void> {
    this.pages.delete(id);
    await this.storage.remove(pageName(id));
  }

  /** Load a page's document; close it when switching away. */
  async openPage(id: string): Promise<OpenPage> {
    const doc = new Y.Doc();
    const { close } = await this.storage.open(pageName(id), doc);
    return {
      id,
      doc,
      fragment: doc.getXmlFragment("default"),
      attrs: doc.getMap("attrs"),
      close: async () => {
        await close();
        doc.destroy();
      },
    };
  }

  async close(): Promise<void> {
    await this.closeIndex();
    this.index.destroy();
  }
}
