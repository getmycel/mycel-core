/** The converter WebAssembly module (`pkg-convert/`) through its TS API. */
import { beforeAll, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { canConvert, convertDocument, initConverter } from "../src/convert";

const fixtures = join(import.meta.dir, "../../../examples/import");

beforeAll(async () => {
  await initConverter(readFileSync(join(import.meta.dir, "../pkg-convert/mycel_convert_wasm_bg.wasm")));
});

describe("convertDocument", () => {
  test("a .docx gives Typst and its images", async () => {
    const converted = await convertDocument("sample.docx", readFileSync(join(fixtures, "libreoffice.docx")));
    expect(converted.source).toContain("== Lists");
    expect(converted.title).toBe("Field notes");
    expect(converted.source.startsWith('#import "template.typ": template\n#show: template\n')).toBe(true);
    expect(converted.files.map((f) => f.path)).toEqual(["template.typ", "media/image1.png"]);
    expect(converted.files[1]?.data).toEqual(new Uint8Array(readFileSync(join(fixtures, "logo.png"))));
  });

  test("Markdown gives Typst", async () => {
    const converted = await convertDocument("notes.md", new TextEncoder().encode("# Hi\n\n- [x] done\n"));
    expect(converted.source).toBe("= Hi\n\n- [x] done\n");
  });

  test("a Markdown image whose file didn't come along becomes its alt text", async () => {
    const markdown = new TextEncoder().encode("![The logo](logo.png)\n");
    const converted = await convertDocument("notes.md", markdown, []);
    expect([converted.source, converted.references, converted.notes]).toEqual([
      "_\\[The logo\\]_\n",
      ["logo.png"],
      ["image logo.png wasn't imported with it"],
    ]);
  });

  test("a Markdown image whose file came along stays an image", async () => {
    const markdown = new TextEncoder().encode("![The logo](logo.png)\n");
    const converted = await convertDocument("notes.md", markdown, ["logo.png"]);
    expect(converted.source).toBe('#image("logo.png", alt: "The logo")\n');
  });

  test("a broken .docx rejects with a message", async () => {
    expect(convertDocument("broken.docx", new Uint8Array([1, 2, 3]))).rejects.toThrow("not a valid .docx file");
  });
});

describe("canConvert", () => {
  test("reads the extension without regard to case", () => {
    expect([canConvert("A.DOCX"), canConvert("b.md"), canConvert("c.typ")]).toEqual([true, true, false]);
  });
});
