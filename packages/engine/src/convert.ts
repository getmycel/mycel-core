/**
 * Converting other documents (`.docx`, Markdown) into a page's Typst source.
 *
 * The converter is its own small WebAssembly module (`pkg-convert/`, built
 * from `crates/convert-wasm`), loaded on first use, so the engine doesn't
 * carry it and nobody downloads it until they import such a file.
 */

/** Extensions `convertDocument` reads, lowercase. */
export const CONVERT_EXTENSIONS = [".docx", ".md", ".markdown"] as const;

/** Whether `name`'s extension is a format `convertDocument` reads. */
export function canConvert(name: string): boolean {
  const lower = name.toLowerCase();
  return CONVERT_EXTENSIONS.some((ext) => lower.endsWith(ext));
}

/** A converted document. */
export interface ConvertedDocument {
  /** The page's Typst source. */
  source: string;
  /** The document's own title (`.docx` properties, Markdown front matter). */
  title?: string;
  /** Files the document carries, relative to it (a `.docx`'s `media/image1.png`). */
  files: { path: string; data: Uint8Array<ArrayBuffer> }[];
  /** Files next to the document that it refers to (a Markdown file's images), relative to it. */
  references: string[];
  /** What wasn't converted, for the user (`2 footnotes left out`). */
  notes: string[];
}

type ConvertModule = typeof import("../pkg-convert/mycel_convert_wasm.js");

let loading: Promise<ConvertModule> | undefined;

/**
 * Load the converter once. Pass the `.wasm` bytes or URL (tests); in a
 * bundler the default URL next to the JS glue works.
 */
export function initConverter(wasm?: BufferSource | URL | string): Promise<ConvertModule> {
  loading ??= import("../pkg-convert/mycel_convert_wasm.js").then(async (module) => {
    await module.default(wasm === undefined ? undefined : { module_or_path: wasm });
    return module;
  });
  // A failed load (offline) may succeed later.
  loading.catch(() => (loading = undefined));
  return loading;
}

/**
 * Convert the file `name` (its extension picks the format). `present` lists
 * the files that came with it, relative to it: a Markdown image whose file
 * isn't among them becomes its alt text, so the page still compiles. Without
 * it every image is kept.
 *
 * @throws when the format is unknown or the file isn't valid, with a message for people.
 */
export async function convertDocument(
  name: string,
  bytes: Uint8Array,
  present?: readonly string[],
): Promise<ConvertedDocument> {
  const module = await initConverter();
  const converted = module.convert(name, bytes, present ? [...present] : undefined);
  try {
    const files = [];
    for (let i = 0; i < converted.fileCount; i++) {
      const path = converted.filePath(i);
      const data = converted.fileData(i);
      if (path !== undefined && data !== undefined) files.push({ path, data: new Uint8Array(data) });
    }
    return {
      source: converted.source,
      title: converted.title ?? undefined,
      files,
      references: converted.references,
      notes: converted.notes,
    };
  } finally {
    converted.free();
  }
}
