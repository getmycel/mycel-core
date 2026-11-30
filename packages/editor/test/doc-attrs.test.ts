/** Which transactions DocAttrsSync writes back to Yjs. */
import { describe, expect, test } from "bun:test";
import { getSchema } from "@tiptap/core";
import { EditorState } from "@tiptap/pm/state";
import { changesDocAttrs } from "../src/doc-attrs";
import { mycelExtensions } from "../src/schema";

const state = EditorState.create({ schema: getSchema(mycelExtensions()) });

describe("changesDocAttrs", () => {
  test("should_be_true_for_a_local_attribute_change", () => {
    expect(changesDocAttrs(state.tr.setDocAttribute("template", { name: "x" }))).toBe(true);
  });

  test("should_be_false_for_a_change_from_yjs", () => {
    expect(changesDocAttrs(state.tr.setDocAttribute("template", null).setMeta("mycelDocAttrsFromYjs", true))).toBe(false);
  });

  test("should_be_false_for_content_edits", () => {
    expect(changesDocAttrs(state.tr.insertText("hi", 1))).toBe(false);
  });
});
