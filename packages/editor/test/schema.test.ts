/**
 * Spike (b): the Tiptap schema must accept the block JSON produced by the Rust
 * importer (`mycel-doc-model`) and preserve it unchanged.
 *
 * Fixtures are generated with `bun run fixtures` from real Typst documents,
 * including starter files of Typst Universe templates.
 */
import { describe, expect, test } from "bun:test";
import { mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { getSchema } from "@tiptap/core";
import { Node as PMNode } from "@tiptap/pm/model";
import { mycelExtensions } from "../src/schema";

type Json = { [key: string]: unknown };

const schema = getSchema(mycelExtensions());
const fixturesDir = join(import.meta.dir, "fixtures");
const fixtures = readdirSync(fixturesDir).filter((f) => f.endsWith(".json"));

/** Link attributes Tiptap adds with defaults; the Typst side ignores them. */
const LINK_DEFAULTS = new Set(["target", "rel", "class", "title"]);

/**
 * Remove values that only differ by representation: `null`/`false`/empty
 * attributes (schema defaults) and Tiptap-only link attributes. Marks are
 * compared as a set.
 */
function normalize(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(normalize);
  if (value === null || typeof value !== "object") return value;
  const node = value as Json;
  const out: Json = {};
  for (const [key, child] of Object.entries(node)) {
    if (key === "attrs") {
      const attrs: Json = {};
      for (const [name, attr] of Object.entries(child as Json)) {
        if (attr === null || attr === false) continue;
        if (Array.isArray(attr) && attr.length === 0) continue;
        if (node.type === "link" && LINK_DEFAULTS.has(name)) continue;
        // Table cells span one column and row unless the importer says more.
        if ((name === "colspan" || name === "rowspan") && attr === 1) continue;
        attrs[name] = attr;
      }
      if (Object.keys(attrs).length > 0) out.attrs = attrs;
    } else if (key === "marks") {
      const marks = (normalize(child) as Json[]).sort((a, b) =>
        String(a.type).localeCompare(String(b.type)),
      );
      if (marks.length > 0) out.marks = marks;
    } else if (key === "content") {
      const content = normalize(child) as unknown[];
      if (content.length > 0) out.content = content;
    } else {
      out[key] = normalize(child);
    }
  }
  return out;
}

describe("Tiptap schema accepts Rust importer output", () => {
  test("fixtures exist", () => {
    expect(fixtures.length).toBeGreaterThan(5);
  });

  for (const file of fixtures) {
    test(file, () => {
      const json = JSON.parse(readFileSync(join(fixturesDir, file), "utf8"));
      const doc = PMNode.fromJSON(schema, json);
      // Throws if the content violates the schema (e.g. a list item
      // without a leading paragraph).
      doc.check();
      expect(normalize(doc.toJSON())).toEqual(normalize(json));
      // Hand Tiptap's own JSON back to the Rust side (checked by the
      // `tiptap_output_should_serialize_like_the_original` cargo test).
      const outDir = join(fixturesDir, "tiptap-out");
      mkdirSync(outDir, { recursive: true });
      writeFileSync(join(outDir, file), JSON.stringify(doc.toJSON(), null, 2));
    });
  }
});

test("kitchen sink covers every block type", () => {
  const json = JSON.parse(readFileSync(join(fixturesDir, "kitchen-sink.json"), "utf8"));
  const types = new Set<string>();
  PMNode.fromJSON(schema, json).descendants((node) => {
    types.add(node.type.name);
  });
  for (const type of [
    "heading", "title", "paragraph", "bulletList", "orderedList", "taskList", "taskItem",
    "blockquote", "codeBlock", "horizontalRule", "image", "mathBlock",
    "mathInline", "rawTypst", "functionBlock", "hardBreak",
  ]) {
    expect(types).toContain(type);
  }
});
