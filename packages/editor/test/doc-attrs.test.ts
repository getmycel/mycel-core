/** Which transactions DocAttrsSync writes back to Yjs. */
import { describe, expect, test } from "bun:test";
import { getSchema } from "@tiptap/core";
import { EditorState, type Plugin, Plugin as PluginClass, type Transaction } from "@tiptap/pm/state";
import type { EditorView } from "@tiptap/pm/view";
import * as Y from "yjs";
import { changesDocAttrs, DocAttrsSync } from "../src/doc-attrs";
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

/**
 * The sync plugin on a minimal stand-in for an `EditorView` (no DOM here):
 * dispatching applies the transaction and runs the plugin view's `update`.
 */
function syncedView(map: Y.Map<unknown>, extra: Plugin[] = []) {
  const addPlugins = DocAttrsSync.config.addProseMirrorPlugins as (this: unknown) => Plugin[];
  const [plugin] = addPlugins.call({ options: { map, keys: ["template"] } });
  if (!plugin?.spec.view) throw new Error("no sync plugin");
  let current = EditorState.create({ schema: state.schema, plugins: [plugin, ...extra] });
  const view = {
    get state() {
      return current;
    },
    dispatch(tr: Transaction) {
      current = current.applyTransaction(tr).state;
      pluginView.update?.(view as unknown as EditorView, current);
    },
  };
  const pluginView = plugin.spec.view(view as unknown as EditorView);
  return view;
}

/** Lets the plugin's first pull (a microtask) run. */
const settle = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

describe("DocAttrsSync", () => {
  test("should_load_stored_attributes_when_the_editor_opens", async () => {
    const map = new Y.Doc().getMap<unknown>("attrs");
    map.set("template", { name: "stored" });
    const view = syncedView(map);
    await settle();
    expect(view.state.doc.attrs.template).toEqual({ name: "stored" });
  });

  test("should_store_later_local_changes", async () => {
    const map = new Y.Doc().getMap<unknown>("attrs");
    const view = syncedView(map);
    await settle();
    view.dispatch(view.state.tr.setDocAttribute("template", { name: "later" }));
    expect(map.get("template")).toEqual({ name: "later" });
  });

  test("should_store_a_change_that_another_plugin_appends_to", async () => {
    // Tiptap's trailing node and the Yjs binding append transactions to an
    // import; the attribute change must still be stored.
    const appender = new PluginClass({
      appendTransaction: (trs, _old, next) =>
        trs.some((tr) => tr.getMeta("appendedTransaction")) ? null : next.tr.setMeta("appended", true),
    });
    const map = new Y.Doc().getMap<unknown>("attrs");
    const view = syncedView(map, [appender]);
    await settle();
    view.dispatch(view.state.tr.setDocAttribute("template", { name: "ieee" }));
    expect(map.get("template")).toEqual({ name: "ieee" });
  });

  test("should_show_a_change_from_another_editor_on_the_same_page", async () => {
    // Split panes: two editors share the page's map.
    const map = new Y.Doc().getMap<unknown>("attrs");
    const left = syncedView(map);
    const right = syncedView(map);
    await settle();
    left.dispatch(left.state.tr.setDocAttribute("template", { name: "a5" }));
    expect(right.state.doc.attrs.template).toEqual({ name: "a5" });
  });
});
