/**
 * A page's editable text files: included `.typ` chapters, bibliographies and
 * data files. Unlike images, which stay content-addressed assets, these live
 * in the page's Yjs document as `Y.Text` (`OpenPage.sources`), so they can be
 * edited and later synced like the page itself.
 */
import * as Y from "yjs";
import type { AssetStore } from "./assets";

/**
 * One source: plain text, or the blocks of a `.typ` chapter once it has been
 * opened in the block editor (the same Tiptap content as the page itself,
 * serialized back to Typst for the engine and exports).
 */
export type Source = Y.Text | Y.XmlFragment;

/** Whether `source` holds blocks rather than text. */
export function isBlockSource(source: Source): source is Y.XmlFragment {
  return source instanceof Y.XmlFragment;
}

/** Extensions kept as editable sources rather than assets. */
const SOURCE_EXTENSIONS = new Set(["typ", "bib", "yml", "yaml", "csv", "tsv", "json", "toml", "txt", "md", "xml"]);

/** Larger text files stay assets: a `Y.Text` that size is slow to edit and sync. */
export const MAX_SOURCE_BYTES = 1024 * 1024;

/** Whether a file at `path` belongs in the page's sources (by its extension). */
export function isSourcePath(path: string): boolean {
  const name = path.slice(path.lastIndexOf("/") + 1);
  const dot = name.lastIndexOf(".");
  return dot > 0 && SOURCE_EXTENSIONS.has(name.slice(dot + 1).toLowerCase());
}

/**
 * The text of a file at `path` if it should be a source: a source extension,
 * at most `MAX_SOURCE_BYTES`, and valid UTF-8. Otherwise `undefined`, and the
 * file stays an asset.
 */
export function sourceText(path: string, bytes: Uint8Array): string | undefined {
  if (!isSourcePath(path) || bytes.byteLength > MAX_SOURCE_BYTES) return undefined;
  try {
    // ignoreBOM keeps a leading byte-order mark in the text, so the file round-trips byte for byte.
    return new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes);
  } catch {
    return undefined;
  }
}

/** A new `Y.Text` holding `text`, ready to put in a sources map. */
export function newSource(text: string): Y.Text {
  const source = new Y.Text();
  source.insert(0, text);
  return source;
}

/**
 * Move the text files a page still keeps as assets (pages saved before
 * sources existed) into its sources, in one transaction. The bytes stay in
 * `assets` until the next collection finds no page using them. Returns the
 * paths moved.
 */
export async function moveTextAssets(
  page: { doc: Y.Doc; files: Y.Map<string>; sources: Y.Map<Source> },
  assets: Pick<AssetStore, "get">,
): Promise<string[]> {
  const candidates = [...page.files.entries()].filter(([path]) => isSourcePath(path));
  if (!candidates.length) return [];
  const texts = await Promise.all(
    candidates.map(async ([path, key]) => {
      const asset = await assets.get(key);
      return { path, key, text: asset ? sourceText(path, asset.bytes) : undefined };
    }),
  );
  const moved: string[] = [];
  page.doc.transact(() => {
    for (const { path, key, text } of texts) {
      // Skip files changed meanwhile, and ones that must stay assets.
      if (text === undefined || page.files.get(path) !== key) continue;
      if (!page.sources.has(path)) page.sources.set(path, newSource(text));
      page.files.delete(path);
      moved.push(path);
    }
  });
  return moved;
}
