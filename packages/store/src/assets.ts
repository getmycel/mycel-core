/**
 * Binary files a page uses next to its document, mostly images (text files
 * are sources, see `sources.ts`). The bytes live once per content in an `AssetStore`, keyed
 * by their SHA-256; a page's Yjs document only maps project paths to those
 * keys (`OpenPage.files`), so syncing a page later moves small strings and
 * each file's bytes are uploaded once.
 */
import type * as Y from "yjs";

/** A stored file's bytes. */
export interface Asset {
  bytes: Uint8Array<ArrayBuffer>;
}

/** Content-addressed file storage, shared by the workspace's pages. */
export interface AssetStore {
  /** Keep `bytes`; returns their key (the same bytes always give the same key). */
  put(bytes: Uint8Array<ArrayBuffer>): Promise<string>;
  get(key: string): Promise<Asset | undefined>;
  /** Forget the bytes under `key` (nothing happens if there are none). */
  delete(key: string): Promise<void>;
  /** Every stored key. */
  keys(): Promise<string[]>;
}

/** Hex SHA-256 of `bytes`. */
export async function assetKey(bytes: Uint8Array<ArrayBuffer>): Promise<string> {
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
  return Array.from(digest, (b) => b.toString(16).padStart(2, "0")).join("");
}

const ASSET_DB = "mycel-assets";
const ASSET_STORE = "assets";

function request<T>(req: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
  });
}

/** Assets in IndexedDB (database `mycel-assets`, bytes as `ArrayBuffer`s). */
export function indexedDbAssets(): AssetStore {
  let db: Promise<IDBDatabase> | undefined;
  const open = () => {
    db ??= new Promise((resolve, reject) => {
      const req = indexedDB.open(ASSET_DB, 1);
      req.onupgradeneeded = () => req.result.createObjectStore(ASSET_STORE);
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => reject(req.error);
    });
    return db;
  };
  return {
    async put(bytes) {
      const key = await assetKey(bytes);
      const store = (await open()).transaction(ASSET_STORE, "readwrite").objectStore(ASSET_STORE);
      // Same key, same bytes: writing again is harmless but skipped.
      if ((await request(store.count(key))) === 0) await request(store.put(bytes.slice().buffer, key));
      return key;
    },
    async get(key) {
      const store = (await open()).transaction(ASSET_STORE).objectStore(ASSET_STORE);
      const buffer = (await request(store.get(key))) as ArrayBuffer | undefined;
      return buffer && { bytes: new Uint8Array(buffer) };
    },
    async delete(key) {
      const store = (await open()).transaction(ASSET_STORE, "readwrite").objectStore(ASSET_STORE);
      await request(store.delete(key));
    },
    async keys() {
      const store = (await open()).transaction(ASSET_STORE).objectStore(ASSET_STORE);
      return (await request(store.getAllKeys())).map(String);
    },
  };
}

/** Assets in memory, for tests and benchmarks. */
export function memoryAssets(): AssetStore {
  const stored = new Map<string, Uint8Array<ArrayBuffer>>();
  return {
    async put(bytes) {
      const key = await assetKey(bytes);
      if (!stored.has(key)) stored.set(key, bytes.slice());
      return key;
    },
    async get(key) {
      const bytes = stored.get(key);
      return bytes && { bytes: bytes.slice() };
    },
    async delete(key) {
      stored.delete(key);
    },
    async keys() {
      return [...stored.keys()];
    },
  };
}

/**
 * A project path for a new file named `name` in `dir` with content `key`:
 * the path already holding that content, else `dir/name`, else
 * `dir/name-2.ext`, `-3`… (skipping paths `taken` reports as used). Names are reduced to safe characters, because the
 * path ends up in Typst source (`#image("assets/photo.png")`).
 */
export function freePath(
  files: Y.Map<string>,
  name: string,
  key: string,
  dir = "assets",
  taken: (path: string) => boolean = () => false,
): string {
  for (const [path, existing] of files) if (existing === key && path.startsWith(`${dir}/`)) return path;
  name = name.split(/[\\/]/).pop() ?? "";
  const dot = name.lastIndexOf(".");
  const ext = dot > 0 ? name.slice(dot + 1).toLowerCase().replace(/[^a-z0-9]/g, "") : "";
  const stem =
    (dot > 0 ? name.slice(0, dot) : name)
      .normalize("NFKD")
      .replace(/[\u0300-\u036f]/g, "")
      .replace(/[^\w-]+/g, "-")
      .replace(/^-+|-+$/g, "")
      .slice(0, 60) || "file";
  const make = (n: number) => `${dir}/${stem}${n > 1 ? `-${n}` : ""}${ext ? `.${ext}` : ""}`;
  let n = 1;
  while (files.has(make(n)) || taken(make(n))) n++;
  return make(n);
}

/**
 * Whether `path` is a safe project-relative path: no leading `/`, no `..`
 * or empty segments, no backslashes. Paths from opened folders and
 * template starters are checked with this before they're kept.
 */
export function isProjectPath(path: string): boolean {
  if (!path || path.startsWith("/") || path.includes("\\")) return false;
  return path.split("/").every((segment) => segment !== "" && segment !== "." && segment !== "..");
}
