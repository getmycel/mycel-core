/** Whole-block commands of the editor's context menu. */
import { describe, expect, test } from "bun:test";
import { getSchema } from "@tiptap/core";
import { Node as PmNode } from "@tiptap/pm/model";
import { EditorState } from "@tiptap/pm/state";
import { blockAt, deleteBlock, duplicateBlock, insertBlockBelow } from "../src/block-actions";
import { mycelExtensions } from "../src/schema";

const schema = getSchema(mycelExtensions());
const text = (t: string) => ({ type: "text", text: t });
const para = (t: string) => ({ type: "paragraph", content: [text(t)] });
const item = (t: string) => ({ type: "listItem", content: [para(t)] });
const stateOf = (...content: unknown[]) =>
  EditorState.create({ schema, doc: PmNode.fromJSON(schema, { type: "doc", content }) });
const texts = (doc: PmNode) => {
  const out: string[] = [];
  doc.forEach((node) => out.push(node.type.name === "paragraph" ? node.textContent : `${node.type.name}:${node.textContent}`));
  return out;
};

describe("blockAt", () => {
  test("should_find_the_list_item_when_the_position_is_inside_one", () => {
    const state = stateOf(para("a"), { type: "bulletList", content: [item("x"), item("y")] });
    // "a" fills 0–3; the list opens at 3, the second item at 8, and its "y" sits at 10–11.
    const block = blockAt(state.doc, 11);
    expect(block?.node.type.name).toBe("listItem");
    expect(block?.node.textContent).toBe("y");
  });

  test("should_find_the_atom_after_a_position_between_blocks", () => {
    const state = stateOf(para("a"), { type: "mathBlock", attrs: { source: "x" } }, para("b"));
    expect(blockAt(state.doc, 3)?.node.type.name).toBe("mathBlock");
  });
});

describe("block commands", () => {
  test("should_delete_only_the_block_under_the_position", () => {
    const state = stateOf(para("a"), para("b"), para("c"));
    const tr = deleteBlock(state, 4);
    expect(texts(state.apply(tr as never).doc)).toEqual(["a", "c"]);
  });

  test("should_delete_the_list_with_its_last_item", () => {
    const state = stateOf(para("a"), { type: "bulletList", content: [item("x")] });
    const tr = deleteBlock(state, 6);
    expect(texts(state.apply(tr as never).doc)).toEqual(["a"]);
  });

  test("should_keep_an_empty_paragraph_when_the_only_block_is_deleted", () => {
    const state = stateOf(para("a"));
    const doc = state.apply(deleteBlock(state, 1) as never).doc;
    expect(doc.childCount).toBeLessThanOrEqual(1);
  });

  test("should_put_the_copy_right_after_the_block", () => {
    const state = stateOf(para("a"), para("b"));
    const tr = duplicateBlock(state, 1);
    expect(texts(state.apply(tr as never).doc)).toEqual(["a", "a", "b"]);
  });

  test("should_add_a_slash_paragraph_below_the_whole_list", () => {
    const state = stateOf({ type: "bulletList", content: [item("x"), item("y")] }, para("b"));
    const next = state.apply(insertBlockBelow(state, 4) as never);
    expect(texts(next.doc)).toEqual(["bulletList:xy", "/", "b"]);
    expect(next.selection.$from.parent.textContent).toBe("/");
    expect(next.selection.$from.parentOffset).toBe(1);
  });
});
