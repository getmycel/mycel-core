/**
 * Keeps document attributes (the `template` header and the default
 * template's options) in a Yjs map. The
 * ProseMirror ↔ Yjs binding syncs only the document's content, so without
 * this the template would be lost on reload and, later, between devices.
 */
import { Extension } from "@tiptap/core";
import { Plugin, PluginKey, type Transaction } from "@tiptap/pm/state";
import { DocAttrStep } from "@tiptap/pm/transform";
import type * as Y from "yjs";

/** Options of `DocAttrsSync`. */
export interface DocAttrsSyncOptions {
  /** The page's attribute map (`OpenPage.attrs` from `@mycel/store`). */
  map: Y.Map<unknown> | null;
  /** The document attributes to keep. */
  keys: readonly string[];
}

const syncKey = new PluginKey<boolean>("mycelDocAttrsSync");
/** Marks transactions that carry values from Yjs, so they aren't written back. */
const FROM_YJS = "mycelDocAttrsFromYjs";

/** Whether `tr` changed a document attribute on the user's behalf (not from Yjs). */
export function changesDocAttrs(tr: Transaction): boolean {
  return !tr.getMeta(FROM_YJS) && tr.steps.some((step) => step instanceof DocAttrStep);
}

const same = (a: unknown, b: unknown) => JSON.stringify(a ?? null) === JSON.stringify(b ?? null);

/** Mirrors document attributes to and from a Yjs map. Add it with `Collaboration`. */
export const DocAttrsSync = Extension.create<DocAttrsSyncOptions>({
  name: "mycelDocAttrsSync",
  addOptions() {
    return { map: null, keys: ["template", "defaultTemplateArgs"] };
  },
  addProseMirrorPlugins() {
    const { map, keys } = this.options;
    if (!map) return [];
    return [
      new Plugin<boolean>({
        key: syncKey,
        // Whether the latest transaction changed attributes locally. Other
        // plugins may append transactions to it (trailing node, Yjs); those
        // keep the flag, or the change would never be written.
        state: {
          init: () => false,
          apply: (tr, changed) => changesDocAttrs(tr) || (Boolean(tr.getMeta("appendedTransaction")) && changed),
        },
        view(view) {
          /** Writes are held back until the map's values are in the document. */
          let ready = false;
          // This view's own writes. Per view: two editors on one page (split
          // panes) share the map and must each see the other's writes.
          const origin = {};
          const pull = (changed: Iterable<string>) => {
            let tr = view.state.tr;
            for (const key of changed) {
              if (!keys.includes(key) || same(view.state.doc.attrs[key], map.get(key))) continue;
              tr = tr.setDocAttribute(key, map.get(key) ?? null);
            }
            if (tr.docChanged) view.dispatch(tr.setMeta(FROM_YJS, true).setMeta("addToHistory", false));
          };
          const observer = (event: Y.YMapEvent<unknown>, transaction: Y.Transaction) => {
            if (transaction.origin !== origin) pull(event.keysChanged);
          };
          map.observe(observer);
          // The view is still being built; pull once it is.
          queueMicrotask(() => {
            pull(keys);
            ready = true;
          });
          return {
            update(view) {
              if (!ready || !syncKey.getState(view.state)) return;
              map.doc?.transact(() => {
                for (const key of keys) {
                  const value = view.state.doc.attrs[key];
                  if (same(value, map.get(key))) continue;
                  if (value == null) map.delete(key);
                  else map.set(key, value);
                }
              }, origin);
            },
            destroy: () => map.unobserve(observer),
          };
        },
      }),
    ];
  },
});
