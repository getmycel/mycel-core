/** Page sources: the text files a page edits in its Yjs document. */
import { describe, expect, test } from "bun:test";
import * as Y from "yjs";
import { type Source, MAX_SOURCE_BYTES, isSourcePath, memoryAssets, moveTextAssets, newSource, sourceText } from "../src/index";

const encode = (text: string) => new TextEncoder().encode(text);

describe("isSourcePath", () => {
  test("isSourcePath should accept paths with a source extension", () => {
    expect(isSourcePath("chapters/intro.typ")).toBe(true);
    expect(isSourcePath("refs.bib")).toBe(true);
    expect(isSourcePath("a.yaml")).toBe(true);
  });

  test("isSourcePath should match the extension case-insensitively", () => {
    expect(isSourcePath("data/x.CSV")).toBe(true);
  });

  test("isSourcePath should reject paths whose extension is not a source extension", () => {
    expect(isSourcePath("photo.png")).toBe(false);
  });

  test("isSourcePath should reject a bare name with no dot", () => {
    expect(isSourcePath("typ")).toBe(false);
  });

  test("isSourcePath should reject a dotfile with no stem", () => {
    expect(isSourcePath(".bib")).toBe(false);
  });

  test("isSourcePath should judge only the final path segment", () => {
    expect(isSourcePath("dir.typ/photo.png")).toBe(false);
  });
});

describe("sourceText", () => {
  test("sourceText should return the text for valid UTF-8 in a source file", () => {
    expect(sourceText("refs.bib", encode("@book{a, title={Ünïcode}}"))).toBe("@book{a, title={Ünïcode}}");
  });

  test("sourceText should return undefined when the path is not a source", () => {
    expect(sourceText("photo.png", encode("not really a png"))).toBeUndefined();
  });

  test("sourceText should return undefined when bytes aren't UTF-8", () => {
    expect(sourceText("refs.bib", new Uint8Array([0xff, 0xfe, 0x00]))).toBeUndefined();
  });

  test("sourceText should return undefined when bytes exceed MAX_SOURCE_BYTES", () => {
    const tooBig = new Uint8Array(MAX_SOURCE_BYTES + 1).fill(0x61);
    expect(sourceText("big.txt", tooBig)).toBeUndefined();
  });

  test("sourceText should return the text when bytes are exactly MAX_SOURCE_BYTES", () => {
    const atLimit = new Uint8Array(MAX_SOURCE_BYTES).fill(0x61);
    expect(sourceText("big.txt", atLimit)?.length).toBe(MAX_SOURCE_BYTES);
  });
});

describe("newSource", () => {
  test("newSource should hold the given text once set in a doc", () => {
    const doc = new Y.Doc();
    const sources = doc.getMap<Source>("sources");
    sources.set("refs.bib", newSource("@book{a}"));
    expect(sources.get("refs.bib")?.toString()).toBe("@book{a}");
  });
});

describe("moveTextAssets", () => {
  const setup = () => {
    const doc = new Y.Doc();
    const page = {
      doc,
      files: doc.getMap<string>("files"),
      sources: doc.getMap<Source>("sources"),
    };
    return { page, assets: memoryAssets() };
  };

  test("moveTextAssets should move text files into sources and keep non-text files as assets", async () => {
    const { page, assets } = setup();
    page.files.set("chapters/intro.typ", await assets.put(encode("= Intro")));
    page.files.set("refs.bib", await assets.put(encode("@book{a}")));
    page.files.set("photo.png", await assets.put(new Uint8Array([0x89, 0x50, 0x4e, 0x47])));

    const moved = await moveTextAssets(page, assets);

    expect([...moved].sort()).toEqual(["chapters/intro.typ", "refs.bib"]);
    expect(page.sources.get("chapters/intro.typ")?.toString()).toBe("= Intro");
    expect(page.sources.get("refs.bib")?.toString()).toBe("@book{a}");
    expect(Object.keys(page.files.toJSON())).toEqual(["photo.png"]);
  });

  test("moveTextAssets should leave the moved bytes in the asset store", async () => {
    const { page, assets } = setup();
    const key = await assets.put(encode("@book{a}"));
    page.files.set("refs.bib", key);

    await moveTextAssets(page, assets);

    expect(await assets.keys()).toEqual([key]);
  });

  test("moveTextAssets should keep a text file whose bytes are invalid UTF-8 as an asset", async () => {
    const { page, assets } = setup();
    const key = await assets.put(new Uint8Array([0xff, 0xfe, 0x00]));
    page.files.set("bad.txt", key);

    const moved = await moveTextAssets(page, assets);

    expect(moved).toEqual([]);
    expect(page.files.get("bad.txt")).toBe(key);
    expect(page.sources.has("bad.txt")).toBe(false);
  });

  test("moveTextAssets should keep a files entry whose key has no bytes in the store", async () => {
    const { page, assets } = setup();
    page.files.set("ghost.bib", "missing-key");

    const moved = await moveTextAssets(page, assets);

    expect(moved).toEqual([]);
    expect(page.files.get("ghost.bib")).toBe("missing-key");
    expect(page.sources.has("ghost.bib")).toBe(false);
  });

  test("moveTextAssets should return nothing and change nothing when the page has no text files", async () => {
    const { page, assets } = setup();
    page.files.set("photo.png", await assets.put(new Uint8Array([0x89, 0x50, 0x4e, 0x47])));
    const before = page.files.toJSON();
    let updates = 0;
    page.doc.on("update", () => updates++);

    expect(await moveTextAssets(page, assets)).toEqual([]);

    expect(page.files.toJSON()).toEqual(before);
    expect(page.sources.size).toBe(0);
    expect(updates).toBe(0);
  });

  test("moveTextAssets should apply every move in one transaction", async () => {
    const { page, assets } = setup();
    page.files.set("a.typ", await assets.put(encode("a")));
    page.files.set("b.bib", await assets.put(encode("b")));
    let updates = 0;
    page.doc.on("update", () => updates++);

    await moveTextAssets(page, assets);

    expect(updates).toBe(1);
  });

  test("moveTextAssets should not overwrite an existing source but still remove the asset entry", async () => {
    const { page, assets } = setup();
    page.sources.set("refs.bib", newSource("existing source"));
    page.files.set("refs.bib", await assets.put(encode("incoming asset")));

    const moved = await moveTextAssets(page, assets);

    expect(moved).toEqual(["refs.bib"]);
    expect(page.sources.get("refs.bib")?.toString()).toBe("existing source");
    expect(page.files.has("refs.bib")).toBe(false);
  });
});
