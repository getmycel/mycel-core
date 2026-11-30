/** Click-to-block: paths from the Rust serializer → editor positions. */
import { describe, expect, test } from "bun:test";
import { getSchema } from "@tiptap/core";
import { Node as PmNode } from "@tiptap/pm/model";
import { NodeSelection, TextSelection } from "@tiptap/pm/state";
import { mycelExtensions } from "../src/schema";
import { blockSelection, caretInBlock, caretLocation, posAtPath, textOffsetFromSource } from "../src/reveal";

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

describe("textOffsetFromSource", () => {
  test("should_skip_heading_markers", () => {
    expect(textOffsetFromSource("= Intro", "Introduction")).toBe(5);
  });

  test("should_skip_strong_and_emphasis_markers", () => {
    expect(textOffsetFromSource("Some *bold* te", "Some bold text")).toBe(12);
  });

  test("should_skip_escapes_and_shorthands", () => {
    expect(textOffsetFromSource("a\\*b~c", "a*b\u00a0c")).toBe(5);
  });

  test("should_return_zero_before_any_text", () => {
    expect(textOffsetFromSource("- [ ] ", "task")).toBe(0);
  });
});

describe("caretInBlock", () => {
  test("should_place_caret_in_first_paragraph_of_list_item", () => {
    const pos = posAtPath(doc, [1, 1]) ?? -1;
    const caret = caretInBlock(doc, pos, "- d");
    expect(caret).toBeDefined();
    expect(doc.resolve(caret ?? 0).parent.textContent).toBe("d");
    expect(doc.resolve(caret ?? 0).parentOffset).toBe(1);
  });

  test("should_place_caret_mid_text", () => {
    expect(doc.resolve(caretInBlock(doc, 0, "a") ?? 0).parentOffset).toBe(1);
  });

  test("should_give_up_on_blocks_without_text", () => {
    expect(caretInBlock(doc, posAtPath(doc, [2]) ?? -1, "$ x")).toBeUndefined();
  });
});

describe("caretLocation", () => {
  test("should_return_textblock_path_and_text_before_caret", () => {
    // In the second item's paragraph ("d"), after its only character.
    const pos = (posAtPath(doc, [1, 1, 0]) ?? -1) + 2;
    expect(caretLocation(TextSelection.create(doc, pos))).toEqual({ path: [1, 1, 0], text: "d" });
  });

  test("should_end_path_at_node_when_atom_is_selected", () => {
    const selection = NodeSelection.create(doc, posAtPath(doc, [2]) ?? -1);
    expect(caretLocation(selection)).toEqual({ path: [2], text: "" });
  });
});
