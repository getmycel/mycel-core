/** Click-to-block: paths from the Rust serializer → editor positions. */
import { describe, expect, test } from "bun:test";
import { getSchema } from "@tiptap/core";
import { Node as PmNode } from "@tiptap/pm/model";
import { NodeSelection, TextSelection } from "@tiptap/pm/state";
import { mycelExtensions } from "../src/schema";
import { blockSelection, posAtPath } from "../src/reveal";

const schema = getSchema(mycelExtensions());
const text = (t: string) => ({ type: "text", text: t });
const para = (t: string) => ({ type: "paragraph", content: [text(t)] });
const item = (t: string) => ({ type: "listItem", content: [para(t)] });

// <p>ab</p> = 4, <ul><li><p>c</p></li><li><p>d</p></li></ul>, $x$
const doc = PmNode.fromJSON(schema, {
  type: "doc",
  content: [
    para("ab"),
    { type: "bulletList", content: [item("c"), item("d")] },
    { type: "mathBlock", attrs: { source: "x" } },
  ],
});

describe("posAtPath", () => {
  test("should_return_position_before_top_level_block", () => {
    expect(posAtPath(doc, [0])).toBe(0);
    expect(posAtPath(doc, [1])).toBe(4);
  });

  test("should_return_position_before_nested_block", () => {
    // The list starts at 4, its content at 5; the first item is 5 long.
    expect(posAtPath(doc, [1, 1])).toBe(10);
    expect(doc.nodeAt(10)?.type.name).toBe("listItem");
  });

  test("should_return_undefined_when_path_is_stale", () => {
    expect(posAtPath(doc, [7])).toBeUndefined();
    expect(posAtPath(doc, [0, 0, 0])).toBeUndefined();
    expect(posAtPath(doc, [])).toBeUndefined();
  });
});

describe("blockSelection", () => {
  test("should_put_caret_at_start_of_text_when_block_has_text", () => {
    const selection = blockSelection(doc, posAtPath(doc, [1, 1]) ?? -1);
    expect(selection).toBeInstanceOf(TextSelection);
    expect(selection.$from.parent.textContent).toBe("d");
    expect(selection.$from.parentOffset).toBe(0);
  });

  test("should_select_node_when_block_is_atom", () => {
    const pos = posAtPath(doc, [2]) ?? -1;
    const selection = blockSelection(doc, pos);
    expect(selection).toBeInstanceOf(NodeSelection);
    expect(selection.from).toBe(pos);
  });
});
