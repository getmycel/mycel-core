/** Front matter helpers: the heading outline and argument kinds. */
import { describe, expect, test } from "bun:test";
import { getSchema, type JSONContent } from "@tiptap/core";
import { Node as PmNode } from "@tiptap/pm/model";
import { argKind, documentOutline, paramLabel, stringValue, typstString } from "../src/front-matter";
import { mycelExtensions } from "../src/schema";

const schema = getSchema(mycelExtensions());
const heading = (level: number, text: string): JSONContent => ({
  type: "heading",
  attrs: { level },
  content: text ? [{ type: "text", text }] : [],
});
const para = (text: string): JSONContent => ({ type: "paragraph", content: [{ type: "text", text }] });

describe("documentOutline", () => {
  const doc = PmNode.fromJSON(schema, {
    type: "doc",
    content: [
      heading(1, "Introduction"),
      para("text"),
      heading(2, "Background"),
      heading(4, "Too deep"),
      heading(1, ""),
      {
        type: "functionBlock",
        attrs: { name: "appendix", args: [], hasBody: true },
        content: [heading(1, "Interview guide")],
      },
    ],
  });

  test("should_list_headings_with_their_paths", () => {
    expect(documentOutline(doc)).toEqual([
      { level: 1, text: "Introduction", path: [0] },
      { level: 2, text: "Background", path: [2] },
      { level: 1, text: "Interview guide", path: [5, 0] },
    ]);
  });

  test("should_respect_the_depth", () => {
    expect(documentOutline(doc, 1).map((e) => e.text)).toEqual(["Introduction", "Interview guide"]);
  });
});

describe("argument kinds", () => {
  test("should_tell_content_strings_and_code_apart", () => {
    expect([argKind("[My *title*]"), argKind('"Maija"'), argKind("48"), argKind('("a", "b")')]).toEqual([
      "content",
      "string",
      "code",
      "code",
    ]);
  });

  test("should_round_trip_strings_with_quotes_and_backslashes", () => {
    const text = 'Say "hi" \\ there\nnext';
    expect(stringValue(typstString(text))).toBe(text);
  });

  test("should_label_parameters_readably", () => {
    expect([paramLabel("page-count"), paramLabel("title")]).toEqual(["Page count", "Title"]);
  });
});
