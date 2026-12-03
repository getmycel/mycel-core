/** Block documents in Yjs fragments without an editor (chapters, the main document while a chapter is shown). */
import { describe, expect, test } from "bun:test";
import type { JSONContent } from "@tiptap/core";
import * as Y from "yjs";
import { fillFragment, fragmentToJson } from "../src/yjs-docs";

const doc: JSONContent = {
  type: "doc",
  content: [
    { type: "heading", attrs: { level: 1 }, content: [{ type: "text", text: "Intro", marks: [{ type: "bold" }] }] },
    { type: "paragraph", content: [{ type: "text", text: "Body text." }] },
  ],
};

describe("fragments", () => {
  test("fillFragment_then_fragmentToJson_should_give_back_the_blocks", () => {
    const ydoc = new Y.Doc();
    const sources = ydoc.getMap<Y.XmlFragment>("sources");
    sources.set("intro.typ", new Y.XmlFragment());
    const fragment = sources.get("intro.typ")!;
    fillFragment(fragment, doc);
    const json = fragmentToJson(fragment);
    expect(json.attrs).toBeUndefined();
    expect(json.content?.map((n) => n.type)).toEqual(["heading", "paragraph"]);
    expect(json.content?.[0]?.content?.[0]).toMatchObject({ text: "Intro", marks: [{ type: "bold" }] });
  });

  test("fillFragment_should_replace_what_was_there", () => {
    const ydoc = new Y.Doc();
    const fragment = ydoc.getXmlFragment("default");
    fillFragment(fragment, doc);
    fillFragment(fragment, { type: "doc", content: [{ type: "paragraph", content: [{ type: "text", text: "Only" }] }] });
    expect(fragmentToJson(fragment).content).toHaveLength(1);
  });

  test("fragmentToJson_should_take_document_attributes_from_the_attrs_map", () => {
    const ydoc = new Y.Doc();
    const fragment = ydoc.getXmlFragment("default");
    fillFragment(fragment, doc);
    const attrs = ydoc.getMap<unknown>("attrs");
    attrs.set("template", { spec: "@preview/x:0.1.0" });
    expect(fragmentToJson(fragment, attrs).attrs).toMatchObject({ template: { spec: "@preview/x:0.1.0" } });
  });
});
