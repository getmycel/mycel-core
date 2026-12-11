/**
 * The WebAssembly engine end to end: compile, the request → fetch → recompile
 * loop of `@mycel/sdk`, block conversion and PDF export.
 */
import { beforeAll, describe, expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import {
  type Fetcher,
  MycelEngine,
  blockAt,
  blocksToTypst,
  cachedPackages,
  cursorOffset,
  describeRequest,
  directFetcher,
  sourceOffsetFromText,
  templateCatalog,
  withFontStore,
  initEngine,
  locateDiagnostics,
  typstToBlocks,
  highlightTypst,
  withHostAllowlist,
  withPluginCatalog,
  catalogPlugins,
} from "../src/index";

const fontsDir = join(import.meta.dir, "../fonts");

/** A fetcher that serves canned data and counts calls. */
function fakeFetcher(): Fetcher & { calls: string[] } {
  const calls: string[] = [];
  return {
    calls,
    async package(spec) {
      calls.push(spec);
      throw new Error("no network in tests");
    },
    async resource(kind, descriptor) {
      calls.push(`${kind} ${descriptor.url}`);
      return {
        status: "ok",
        code: 200,
        contentType: "application/json",
        body: new TextEncoder().encode(JSON.stringify({ stars: 42 })),
      };
    },
  };
}

function engineWithFonts(fetcher: Fetcher): MycelEngine {
  const engine = new MycelEngine(fetcher);
  // The WebAssembly core runs each call synchronously, so the fonts are in
  // before the first compile without awaiting.
  for (const font of readdirSync(fontsDir)) {
    void engine.addFont(readFileSync(join(fontsDir, font)));
  }
  return engine;
}

/** A minimal `.tar.gz` (ustar) with the given text files, as Universe serves packages. */
function tarGz(files: Record<string, string>): Uint8Array {
  const blocks: Uint8Array[] = [];
  const encoder = new TextEncoder();
  for (const [name, text] of Object.entries(files)) {
    const data = encoder.encode(text);
    const header = new Uint8Array(512);
    const put = (offset: number, value: string) => header.set(encoder.encode(value), offset);
    put(0, name);
    put(100, "0000644\0");
    put(108, "0000000\0");
    put(116, "0000000\0");
    put(124, `${data.length.toString(8).padStart(11, "0")}\0`);
    put(136, "00000000000\0");
    put(148, "        ");
    put(156, "0");
    put(257, "ustar\0");
    put(263, "00");
    const sum = header.reduce((a, b) => a + b, 0);
    put(148, `${sum.toString(8).padStart(6, "0")}\0 `);
    blocks.push(header, data, new Uint8Array((512 - (data.length % 512)) % 512));
  }
  blocks.push(new Uint8Array(1024));
  const tar = new Uint8Array(blocks.reduce((n, b) => n + b.length, 0));
  let offset = 0;
  for (const block of blocks) {
    tar.set(block, offset);
    offset += block.length;
  }
  return Bun.gzipSync(tar);
}

beforeAll(async () => {
  await initEngine(readFileSync(join(import.meta.dir, "../pkg/mycel_engine_wasm_bg.wasm")));
});

describe("WasmEngine", () => {
  test("compiles a document to SVG pages", async () => {
    const engine = engineWithFonts(fakeFetcher());
    await engine.setMain("= Hello\nThis is *Mycel* in WebAssembly.");
    const out = (await engine.compile());
    expect(out.ok).toBe(true);
    expect(out.pages).toHaveLength(1);
    expect(out.pages[0]).toStartWith("<svg");
  });

  test("resolves @mycel/sdk requests and recompiles", async () => {
    const fetcher = fakeFetcher();
    const engine = engineWithFonts(fetcher);
    await engine.setMain(`#import "@mycel/sdk:0.1.0": request
#let r = request("https://api.example.com/repo")
#if r.status != "loading" { assert.eq(r.json.stars, 42) }`);
    const passes: boolean[] = [];
    const out = await engine.compileSettled((o) => passes.push(o.requests.length > 0));
    expect(out.ok).toBe(true);
    expect(out.requests).toEqual([]);
    expect(passes).toEqual([true, false]);
    expect(fetcher.calls).toEqual(["http https://api.example.com/repo"]);
  });

  test("reports diagnostics with byte ranges", async () => {
    const engine = engineWithFonts(fakeFetcher());
    await engine.setMain("Hello #unknown-function()");
    const out = (await engine.compile());
    expect(out.ok).toBe(false);
    expect(out.diagnostics[0]).toMatchObject({ severity: "error", file: "/main.typ" });
    expect(out.diagnostics[0].range).toEqual([7, 23]);
  });

  test("locates a diagnostic on the block it points at", async () => {
    const engine = engineWithFonts(fakeFetcher());
    const doc = typstToBlocks("Fine.\n\n- one\n- call #nope(1)\n");
    const { source, spans } = blocksToTypst(doc);
    await engine.setFile("/doc.typ", new TextEncoder().encode(source));
    await engine.setMain('#include "/doc.typ"');
    const out = await engine.compile();
    expect(out.ok).toBe(false);
    const [located] = locateDiagnostics(out.diagnostics, spans);
    expect(located?.path).toEqual([1, 1]);
    expect(locateDiagnostics([{ ...out.diagnostics[0]!, file: "/main.typ" }], spans)[0]?.path).toBeNull();
  });

  test("maps a click on a page back to the source block", async () => {
    const engine = engineWithFonts(fakeFetcher());
    const doc = typstToBlocks("First paragraph.\n\n- one\n- two\n");
    const { source, spans } = blocksToTypst(doc);
    await engine.setFile("/doc.typ", new TextEncoder().encode(source));
    await engine.setMain('#set page(width: 200pt, height: 80pt, margin: 0pt)\n#include "/doc.typ"');
    expect((await engine.compile()).ok).toBe(true);
    const jump = await engine.jumpFromClick(0, 3, 6);
    expect(jump).toMatchObject({ type: "file", file: "/doc.typ" });
    expect(jump?.type === "file" && blockAt(spans, jump.offset)?.path).toEqual([0]);
  });

  test("reports no jump for empty space", async () => {
    const engine = engineWithFonts(fakeFetcher());
    await engine.setMain("#set page(width: 200pt, height: 80pt, margin: 0pt)\nHi");
    expect((await engine.compile()).ok).toBe(true);
    expect(await engine.jumpFromClick(0, 190, 70)).toBeNull();
  });

  test("lists a package's functions after fetching it", async () => {
    const archive = tarGz({
      "typst.toml": '[package]\nname = "demo"\nversion = "0.1.0"\nentrypoint = "lib.typ"\n',
      "lib.typ": '/// The template.\n#let conf(title: [Title], body) = body\n#let accent = blue\n',
    });
    const fetched: string[] = [];
    const engine = engineWithFonts({
      ...fakeFetcher(),
      async package(spec) {
        fetched.push(spec);
        return archive;
      },
    });
    const functions = await engine.packageFunctions("@preview/demo:0.1.0");
    expect(fetched).toEqual(["@preview/demo:0.1.0"]);
    expect(functions).toEqual([
      {
        name: "conf",
        docs: "The template.",
        params: [
          { name: "title", kind: "named", default: "[Title]" },
          { name: "body", kind: "positional", default: null },
        ],
      },
    ]);
  });

  test("rejects when a package can't be fetched", async () => {
    const engine = engineWithFonts(fakeFetcher());
    await expect(engine.packageFunctions("@preview/missing:1.0.0")).rejects.toThrow(/no network/);
  });

  test("reads a template's starter files after fetching it", async () => {
    const archive = tarGz({
      "typst.toml":
        '[package]\nname = "demo"\nversion = "0.1.0"\nentrypoint = "lib.typ"\n\n[template]\npath = "template"\nentrypoint = "main.typ"\n',
      "lib.typ": "#let conf(body) = body\n",
      "template/main.typ": '#import "@preview/demo:0.1.0": conf\n#show: conf\nHi\n',
      "template/refs.bib": "@book{a}",
    });
    const engine = engineWithFonts({ ...fakeFetcher(), package: async () => archive });
    const starter = await engine.templateStarter("@preview/demo:0.1.0");
    expect(starter.entrypoint).toBe("main.typ");
    expect(starter.source).toStartWith('#import "@preview/demo:0.1.0"');
    expect(starter.files.map((f) => [f.path, new TextDecoder().decode(f.data)])).toEqual([["refs.bib", "@book{a}"]]);
  });

  /** A fetcher serving `@preview/chain-1` … `chain-<depth>`, each importing the next. */
  function chainFetcher(depth: number): Fetcher & { calls: string[] } {
    const fetcher = fakeFetcher();
    return {
      ...fetcher,
      async package(spec) {
        fetcher.calls.push(spec);
        const n = Number(spec.match(/chain-(\d+)/)?.[1]);
        const lib = n < depth ? `#import "@preview/chain-${n + 1}:0.1.0": v\n` : "#let v = [deep]\n";
        return tarGz({
          "typst.toml": `[package]\nname = "chain-${n}"\nversion = "0.1.0"\nentrypoint = "lib.typ"\n`,
          "lib.typ": lib,
        });
      },
    };
  }

  test("compileSettled should settle a package chain deeper than ten levels", async () => {
    // Universe templates need up to 18 rounds: each pass finds one more package.
    const fetcher = chainFetcher(15);
    const engine = engineWithFonts(fetcher);
    await engine.setMain('#import "@preview/chain-1:0.1.0": v\n#v');
    const lasts: boolean[] = [];
    const out = await engine.compileSettled((_, last) => lasts.push(last));
    expect(out.ok).toBe(true);
    expect(out.requests).toEqual([]);
    expect(fetcher.calls).toHaveLength(15);
    expect(lasts).toEqual([...Array<boolean>(15).fill(false), true]);
  });

  test("compileSettled should stop at the round cap and leave the rest unresolved", async () => {
    const engine = engineWithFonts(chainFetcher(60));
    await engine.setMain('#import "@preview/chain-1:0.1.0": v\n#v');
    const lasts: boolean[] = [];
    const out = await engine.compileSettled((_, last) => lasts.push(last));
    expect(lasts.at(-1)).toBe(true);
    expect(lasts.filter(Boolean)).toHaveLength(1);
    expect(out.requests.map(describeRequest)).toEqual(["@preview/chain-50:0.1.0"]);
  });

  test("forgets a removed project file", async () => {
    const engine = engineWithFonts(fakeFetcher());
    await engine.setFile("/data.txt", new TextEncoder().encode("hi"));
    await engine.setMain('#read("/data.txt")');
    expect((await engine.compile()).ok).toBe(true);
    expect(await engine.removeFile("/data.txt")).toBe(true);
    expect((await engine.compile()).ok).toBe(false);
  });

  test("reports which project files a compile read", async () => {
    const engine = engineWithFonts(fakeFetcher());
    await engine.setFile("/data.txt", new TextEncoder().encode("hi"));
    await engine.setFile("/unused.txt", new TextEncoder().encode("no"));
    await engine.setMain('#read("/data.txt")');
    expect((await engine.compile()).filesRead).toEqual(["/data.txt"]);
  });

  test("exports PDF", async () => {
    const engine = engineWithFonts(fakeFetcher());
    await engine.setMain("PDF from WebAssembly");
    expect((await engine.compile()).ok).toBe(true);
    expect(new TextDecoder().decode((await engine.pdf()).slice(0, 4))).toBe("%PDF");
  });
});

/** An in-memory stand-in for the Cache API. */
function memoryCaches() {
  const stores = new Map<string, Map<string, Response>>();
  return {
    stores,
    async open(name: string) {
      const store = stores.get(name) ?? new Map<string, Response>();
      stores.set(name, store);
      return {
        async match(request: string) {
          return store.get(request)?.clone();
        },
        async put(request: string, response: Response) {
          store.set(request, response);
        },
      };
    },
  };
}

describe("package cache", () => {
  const archive = new Uint8Array([1, 2, 3]);
  const counting = () => {
    const calls: string[] = [];
    return {
      calls,
      fetcher: {
        ...fakeFetcher(),
        async package(spec: string) {
          calls.push(spec);
          return archive;
        },
      } satisfies Fetcher,
    };
  };

  test("fetches a Universe package once and serves it from the cache after", async () => {
    const { calls, fetcher } = counting();
    const cached = cachedPackages(fetcher, memoryCaches());
    expect(await cached.package("@preview/demo:0.1.0")).toEqual(archive);
    expect(await cached.package("@preview/demo:0.1.0")).toEqual(archive);
    expect(calls).toEqual(["@preview/demo:0.1.0"]);
  });

  test("always fetches packages outside @preview", async () => {
    const { calls, fetcher } = counting();
    const cached = cachedPackages(fetcher, memoryCaches());
    await cached.package("@local/demo:0.1.0");
    await cached.package("@local/demo:0.1.0");
    expect(calls).toEqual(["@local/demo:0.1.0", "@local/demo:0.1.0"]);
  });

  test("falls back to the network when the cache can't be opened", async () => {
    const { calls, fetcher } = counting();
    const broken = { open: () => Promise.reject(new Error("quota")) };
    const cached = cachedPackages(fetcher, broken);
    expect(await cached.package("@preview/demo:0.1.0")).toEqual(archive);
    expect(calls).toEqual(["@preview/demo:0.1.0"]);
  });
});

describe("font store", () => {
  const fontFile = (name: string) => readFileSync(join(fontsDir, name));
  const realFetch = globalThis.fetch;
  /** Serves a store with Libertinus Serif under "my serif" from the test fonts. */
  function serveStore() {
    const requested: string[] = [];
    globalThis.fetch = (async (url: string) => {
      requested.push(String(url));
      if (String(url).endsWith("index.json")) {
        return new Response(JSON.stringify({ "my serif": ["LibertinusSerif-Regular.otf"] }));
      }
      return new Response(fontFile("LibertinusSerif-Regular.otf"));
    }) as typeof fetch;
    return requested;
  }

  test("fetches a known family's files and nothing for unknown ones", async () => {
    const requested = serveStore();
    try {
      const store = withFontStore(fakeFetcher(), "/store");
      expect((await store.font?.("My Serif"))?.length).toBe(1);
      expect(await store.font?.("unknown")).toEqual([]);
      expect(requested).toEqual(["/store/index.json", "/store/LibertinusSerif-Regular.otf"]);
    } finally {
      globalThis.fetch = realFetch;
    }
  });

  test("a font request ends the loop whether or not the store has the family", async () => {
    // The engine without fonts asks for the family; an empty store settles it.
    const engine = new MycelEngine({ ...fakeFetcher(), font: async () => [] });
    await engine.setMain('#set text(font: "TeX Gyre Pagella")\nHi');
    const passes: number[] = [];
    const out = await engine.compileSettled((o) => passes.push(o.requests.length));
    expect(passes).toEqual([1, 0]);
    expect(out.diagnostics.some((d) => d.message === "unknown font family: tex gyre pagella")).toBe(true);
  });

  test("an alias draws with its stand-in, loading it from the store when needed", async () => {
    const doc = (font: string) => `#set text(font: "${font}", fallback: false)\nHi`;
    const served: string[] = [];
    // The store has Libertinus Serif (keyed by its family name); "fancy serif" is an alias for it.
    const fetcher: Fetcher = {
      ...fakeFetcher(),
      fontAlias: async (family) => (family === "fancy serif" ? "libertinus serif" : undefined),
      font: async (family) => {
        served.push(family);
        return family === "libertinus serif" ? [fontFile("LibertinusSerif-Regular.otf")] : [];
      },
    };
    const engine = new MycelEngine(fetcher);
    await engine.setMain(doc("Fancy Serif"));
    const out = await engine.compileSettled();
    expect(out.diagnostics.filter((d) => d.message.startsWith("unknown font family"))).toEqual([]);
    expect(served).toEqual(["libertinus serif"]);

    // Its target loaded, a second alias needs no store files.
    const reference = engineWithFonts(fakeFetcher());
    await reference.setMain(doc("Libertinus Serif"));
    expect((await engine.compileSettled()).pages).toEqual((await reference.compileSettled()).pages);
  });

  test("the store index marks aliases with a family name instead of files", async () => {
    globalThis.fetch = (async () =>
      new Response(JSON.stringify({ arial: "TeX Gyre Heros", "tex gyre heros": ["a.otf"] }))) as typeof fetch;
    try {
      const store = withFontStore(fakeFetcher(), "/store");
      expect(await store.fontAlias?.("Arial")).toBe("tex gyre heros");
      expect(await store.fontAlias?.("tex gyre heros")).toBeUndefined();
      expect(await store.font?.("arial")).toEqual([]);
    } finally {
      globalThis.fetch = realFetch;
    }
  });
});

describe("template catalog", () => {
  const index = [
    { name: "paper", version: "0.9.0", description: "Old", template: { path: "t", entrypoint: "main.typ" } },
    { name: "paper", version: "0.10.0", description: "New", template: { path: "t", entrypoint: "main.typ", thumbnail: "t.png" } },
    { name: "lib-only", version: "1.0.0", description: "Not a template" },
    { name: "alpha", version: "1.0.0", template: { path: "t", entrypoint: "main.typ" }, keywords: ["cv", 3] },
  ];

  test("keeps only template packages, newest version, sorted by name", async () => {
    expect(templateCatalog(index).map((t) => t.spec)).toEqual(["@preview/alpha:1.0.0", "@preview/paper:0.10.0"]);
  });

  test("links a thumbnail only when the template has one", async () => {
    const [alpha, paper] = templateCatalog(index);
    expect([alpha.thumbnailUrl, paper.thumbnailUrl]).toEqual([
      null,
      "https://packages.typst.org/preview/thumbnails/paper-0.10.0-small.webp",
    ]);
  });

  test("tolerates missing or malformed fields", async () => {
    expect(templateCatalog(index)[0]).toMatchObject({ description: "", keywords: ["cv"], categories: [] });
  });
});

describe("block conversion", () => {
  test("typst → blocks → typst", async () => {
    const source = "= Title\n\nSome *bold* text.\n\n- [ ] task\n";
    const doc = typstToBlocks(source);
    expect(doc.type).toBe("doc");
    const { source: again, spans } = blocksToTypst(doc);
    expect(again).toBe(source);
    expect(spans.length).toBeGreaterThan(0);
  });

  test("blockAt picks the innermost block containing an offset", async () => {
    const spans = [
      { path: [0, 0], id: null, start: 2, end: 6 },
      { path: [0, 1], id: null, start: 7, end: 12 },
      { path: [0], id: null, start: 0, end: 12 },
    ];
    expect(blockAt(spans, 8)?.path).toEqual([0, 1]);
    expect(blockAt(spans, 1)?.path).toEqual([0]);
    expect(blockAt(spans, 12)).toBeUndefined();
  });

  test("invalid documents throw", async () => {
    expect(() => blocksToTypst({ type: "doc", content: [{ type: "nope" }] })).toThrow(/unknown node type/);
  });
});

describe("directFetcher", () => {
  test("retries a resource fetch that fails at first", async () => {
    const original = globalThis.fetch;
    let calls = 0;
    globalThis.fetch = (async () => {
      calls += 1;
      if (calls === 1) throw new TypeError("Load failed");
      return new Response('{"stars":42}', {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    }) as unknown as typeof fetch;
    try {
      const response = await directFetcher.resource("http", {
        url: "https://api.example.com/repo",
        method: "GET",
      });
      expect(calls).toBe(2);
      expect(response).toMatchObject({ status: "ok", code: 200 });
    } finally {
      globalThis.fetch = original;
    }
  });

  test("doesn't retry a non-idempotent request", async () => {
    const original = globalThis.fetch;
    let calls = 0;
    globalThis.fetch = (async () => {
      calls += 1;
      throw new TypeError("Load failed");
    }) as unknown as typeof fetch;
    try {
      await expect(
        directFetcher.resource("http", { url: "https://api.example.com/repo", method: "POST" }),
      ).rejects.toThrow("couldn't fetch https://api.example.com/repo");
      expect(calls).toBe(1);
    } finally {
      globalThis.fetch = original;
    }
  });
});

describe("preview updates", () => {
  test("pages that didn't change keep their key and SVG", async () => {
    const engine = engineWithFonts(fakeFetcher());
    await engine.setMain("One\n#pagebreak()\nTwo");
    const first = await engine.compile();
    await engine.setMain("One\n#pagebreak()\nTwo, changed");
    const second = await engine.compile();
    expect([second.pageKeys[0] === first.pageKeys[0], second.pageKeys[1] === first.pageKeys[1]]).toEqual([true, false]);
    // The engine leaves the unchanged page out; MycelEngine fills it back in.
    expect(second.pages[0]).toBe(first.pages[0]);
  });

  test("jumpFromCursor finds the caret's text on its page", async () => {
    const engine = engineWithFonts(fakeFetcher());
    const doc = "First\n#pagebreak()\nSecond";
    await engine.setFile("/doc.typ", new TextEncoder().encode(doc));
    await engine.setMain('#include "/doc.typ"');
    expect((await engine.compile()).ok).toBe(true);
    const points = await engine.jumpFromCursor("/doc.typ", doc.indexOf("Second") + 2);
    expect(points.map((p) => p.page)).toEqual([1]);
  });

  test("regions finds a block's area on its page", async () => {
    const engine = engineWithFonts(fakeFetcher());
    const doc = "First\n#pagebreak()\n#rect(width: 40pt, height: 20pt)";
    await engine.setFile("/doc.typ", new TextEncoder().encode(doc));
    await engine.setMain('#include "/doc.typ"');
    expect((await engine.compile()).ok).toBe(true);
    const start = doc.indexOf("#rect");
    const [rects] = await engine.regions("/doc.typ", [[start, doc.length]]);
    // 20pt plus half of the rect's default 1pt stroke above and below.
    expect(rects?.map((r) => [r.page, Math.round(r.height)])).toEqual([[1, 21]]);
  });
});

describe("sourceOffsetFromText", () => {
  test("skips markup the text doesn't have", () => {
    expect(sourceOffsetFromText("Hello bo", "= Hello *bold*")).toBe("= Hello *bo".length);
  });

  test("is 0 before any text", () => {
    expect(sourceOffsetFromText("", "= Title")).toBe(0);
  });
});

describe("cursorOffset", () => {
  const bytes = (text: string) => new TextEncoder().encode(text).length;
  const heading = "= Ünïcode";
  const item = "- item *one*";
  const source = new TextEncoder().encode(`${heading}\n\n${item}\n`);
  const itemStart = bytes(`${heading}\n\n`);
  const spans = [
    { path: [0], id: null, start: 0, end: bytes(heading) },
    { path: [1], id: null, start: itemStart, end: itemStart + bytes(item) },
    { path: [1, 0], id: null, start: itemStart, end: itemStart + bytes(item) },
  ];

  test("maps text before the caret to a UTF-8 byte offset", () => {
    expect(cursorOffset(spans, source, [0], "Ünï")).toBe(new TextEncoder().encode("= Ünï").length);
  });

  test("uses the innermost span on the caret's path", () => {
    expect(cursorOffset(spans, source, [1, 0, 0], "item o")).toBe(itemStart + "- item *o".length);
  });

  test("is undefined when no span is on the path", () => {
    expect(cursorOffset(spans, source, [5, 0], "x")).toBeUndefined();
  });
});

describe("highlightTypst", () => {
  test("marks calls and strings with Typst's own classes", () => {
    const html = highlightTypst('#figure(caption: [A], "x")');
    expect(html).toContain('<span class="typ-func">figure</span>');
    expect(html).toContain('<span class="typ-str">&quot;x&quot;</span>');
  });

  test("reads math when asked", () => {
    expect(highlightTypst("x^2", true)).toContain("typ-math-op");
  });
});

describe("plugins", () => {
  test("Mycel's GitHub card comes from the plugin catalog and describes its permissions and command", async () => {
    const pluginDir = join(import.meta.dir, "../../../examples/plugins/github-card/0.1.0");
    const archive = tarGz({
      "typst.toml": readFileSync(join(pluginDir, "typst.toml"), "utf8"),
      "lib.typ": readFileSync(join(pluginDir, "lib.typ"), "utf8"),
    });
    const fetched: string[] = [];
    const realFetch = globalThis.fetch;
    globalThis.fetch = (async (url: string | URL | Request) => {
      const href = String(url);
      fetched.push(href);
      if (href === "https://app.test/plugins/index.json") return Response.json({ plugins: ["@mycel/github-card:0.1.0", "@mycel/sdk:0.1.0", 7] });
      if (href === "https://app.test/plugins/github-card-0.1.0.tar.gz") return new Response(archive.slice());
      return new Response("not found", { status: 404 });
    }) as typeof fetch;
    try {
      // The SDK is built in, never a catalog plugin.
      expect(await catalogPlugins("https://app.test/plugins")).toEqual(["@mycel/github-card:0.1.0"]);
      const inner = fakeFetcher();
      const engine = engineWithFonts(withPluginCatalog(inner, "https://app.test/plugins/"));
      const manifest = await engine.pluginManifest("@mycel/github-card:0.1.0");
      expect(fetched).toContain("https://app.test/plugins/github-card-0.1.0.tar.gz");
      expect(inner.calls).toEqual([]);
      await expect(withPluginCatalog(inner, "https://app.test/plugins/").package("@mycel/nope:1.0.0")).rejects.toThrow("isn't one of the plugins");
      // Other packages still go to the inner fetcher.
      await expect(withPluginCatalog(inner, "https://app.test/plugins/").package("@preview/x:1.0.0")).rejects.toThrow("no network");
      expect(inner.calls).toEqual(["@preview/x:1.0.0"]);
      expect(manifest.permissions.http).toEqual(["api.github.com"]);
      expect(manifest.commands[0]).toMatchObject({ name: "github", call: "repo-card" });
    } finally {
      globalThis.fetch = realFetch;
    }
  });

  test("a package without [tool.mycel] is fetched, then refused as a plugin", async () => {
    const archive = tarGz({
      "typst.toml": '[package]\nname = "plain"\nversion = "0.1.0"\nentrypoint = "lib.typ"\n',
      "lib.typ": "#let x = 1\n",
    });
    const engine = engineWithFonts({ ...fakeFetcher(), package: async () => archive });
    await expect(engine.pluginManifest("@preview/plain:0.1.0")).rejects.toThrow(/not a Mycel plugin/);
  });
});

describe("withHostAllowlist", () => {
  test("lets allowed hosts through and reports a blocked host once", async () => {
    const inner = fakeFetcher();
    const blocked: string[] = [];
    const fetcher = withHostAllowlist(inner, (host) => host === "api.github.com", (host) => blocked.push(host));
    const ok = await fetcher.resource("http", { url: "https://api.github.com/repos/x/y" });
    expect(ok.status).toBe("ok");
    const no = await fetcher.resource("http", { url: "https://evil.example/steal" });
    expect(no).toEqual({ status: "error", message: "evil.example isn't allowed in this workspace" });
    await fetcher.resource("http", { url: "https://evil.example/again" });
    expect(blocked).toEqual(["evil.example"]);
    expect(inner.calls).toEqual(["http https://api.github.com/repos/x/y"]);
  });
});
