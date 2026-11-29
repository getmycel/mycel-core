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
  blocksToTypst,
  initEngine,
  typstToBlocks,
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
  for (const font of readdirSync(fontsDir)) {
    engine.addFont(readFileSync(join(fontsDir, font)));
  }
  return engine;
}

beforeAll(async () => {
  await initEngine(readFileSync(join(import.meta.dir, "../pkg/mycel_engine_wasm_bg.wasm")));
});

describe("WasmEngine", () => {
  test("compiles a document to SVG pages", () => {
    const engine = engineWithFonts(fakeFetcher());
    engine.setMain("= Hello\nThis is *Mycel* in WebAssembly.");
    const out = engine.compile();
    expect(out.ok).toBe(true);
    expect(out.pages).toHaveLength(1);
    expect(out.pages[0]).toStartWith("<svg");
  });

  test("resolves @mycel/sdk requests and recompiles", async () => {
    const fetcher = fakeFetcher();
    const engine = engineWithFonts(fetcher);
    engine.setMain(`#import "@mycel/sdk:0.1.0": request
#let r = request("https://api.example.com/repo")
#if r.status != "loading" { assert.eq(r.json.stars, 42) }`);
    const passes: boolean[] = [];
    const out = await engine.compileSettled((o) => passes.push(o.requests.length > 0));
    expect(out.ok).toBe(true);
    expect(out.requests).toEqual([]);
    expect(passes).toEqual([true, false]);
    expect(fetcher.calls).toEqual(["http https://api.example.com/repo"]);
  });

  test("reports diagnostics with byte ranges", () => {
    const engine = engineWithFonts(fakeFetcher());
    engine.setMain("Hello #unknown-function()");
    const out = engine.compile();
    expect(out.ok).toBe(false);
    expect(out.diagnostics[0]).toMatchObject({ severity: "error", file: "/main.typ" });
    expect(out.diagnostics[0].range).toEqual([7, 23]);
  });

  test("exports PDF", () => {
    const engine = engineWithFonts(fakeFetcher());
    engine.setMain("PDF from WebAssembly");
    expect(engine.compile().ok).toBe(true);
    expect(new TextDecoder().decode(engine.pdf().slice(0, 4))).toBe("%PDF");
  });
});

describe("block conversion", () => {
  test("typst → blocks → typst", () => {
    const source = "= Title\n\nSome *bold* text.\n\n- [ ] task\n";
    const doc = typstToBlocks(source);
    expect(doc.type).toBe("doc");
    const { source: again, spans } = blocksToTypst(doc);
    expect(again).toBe(source);
    expect(spans.length).toBeGreaterThan(0);
  });

  test("invalid documents throw", () => {
    expect(() => blocksToTypst({ type: "doc", content: [{ type: "nope" }] })).toThrow(/unknown node type/);
  });
});
