/**
 * Reference menu: typing `@` (at the start of a word) opens a filterable
 * list of the bibliography's entries and the document's labels; choosing one
 * inserts the reference (`@key`, a raw inline node). Escape keeps a literal
 * `@`.
 *
 * It reports the same state shape as the block menu (`SlashMenuState`), so a
 * host can show both with one popup; each item removes the `@query` itself.
 */
import { type Editor, Extension } from "@tiptap/core";
import { Plugin, PluginKey, type EditorState } from "@tiptap/pm/state";
import { referenceTargets, type ReferenceTarget } from "./references";
import type { SlashItem, SlashMenuState } from "./slash";

interface PluginState {
  open?: SlashMenuState;
  /** Escape closes the menu while the query keeps growing from this text. */
  dismissed?: string;
}

export const referenceMenuKey = new PluginKey<PluginState>("mycelReferenceMenu");

/** How many matches the menu lists. */
const LIMIT = 30;

const KIND_LABEL: Record<ReferenceTarget["kind"], string> = {
  citation: "Source",
  heading: "Section",
  figure: "Figure",
  table: "Table",
  equation: "Equation",
  label: "Label",
};

/** The `@query` before a collapsed caret, if it starts a word. */
function queryAt(state: EditorState): { text: string; from: number; to: number } | undefined {
  const { selection } = state;
  if (!selection.empty) return undefined;
  const { $from } = selection;
  if (!$from.parent.isTextblock || $from.parent.type.spec.code) return undefined;
  const before = $from.parent.textBetween(Math.max(0, $from.parentOffset - 40), $from.parentOffset, undefined, "￼");
  const match = /(?:^|[\s(])(@[\p{L}\p{N}_:.-]{0,30})$/u.exec(before);
  if (!match) return undefined;
  return { text: match[1], from: $from.pos - match[1].length, to: $from.pos };
}

/** Targets matching `query` (every word in the key, text, detail or kind). */
export function filterReferences(query: string, targets: readonly ReferenceTarget[]): ReferenceTarget[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  return targets.filter((t) => {
    const haystack = `${t.key} ${t.text} ${t.detail} ${KIND_LABEL[t.kind]}`.toLowerCase();
    return words.every((w) => haystack.includes(w));
  });
}

function item(target: ReferenceTarget, from: number, to: number): SlashItem {
  return {
    id: `ref:${target.key}`,
    label: target.text,
    hint: `${KIND_LABEL[target.kind]} · @${target.key}`,
    keywords: target.detail,
    run: (editor) =>
      editor
        .chain()
        .focus()
        .insertContentAt({ from, to }, [{ type: "rawInline", attrs: { source: `@${target.key}` } }, { type: "text", text: " " }])
        .run(),
  };
}

/** Options of the reference menu extension. */
export interface ReferenceMenuOptions {
  /** Called whenever the menu opens, closes, filters or moves its highlight. */
  onChange: (state: SlashMenuState | undefined) => void;
  /** DOM id of the host's listbox (for `aria-controls`); items get `${listboxId}-${index}`. */
  listboxId: string;
}

/** The reference menu as a Tiptap extension; needs `References` for the bibliography. */
export const ReferenceMenu = Extension.create<ReferenceMenuOptions>({
  name: "mycelReferenceMenu",
  addOptions() {
    return { onChange: () => {}, listboxId: "slash-menu" };
  },
  addProseMirrorPlugins() {
    const { editor, options } = this;
    let last: SlashMenuState | undefined;
    const run = (target: Editor, open: SlashMenuState) => open.items[open.active]?.run(target);
    return [
      new Plugin<PluginState>({
        key: referenceMenuKey,
        state: {
          init: () => ({}),
          apply(tr, prev, _old, state) {
            const meta = tr.getMeta(referenceMenuKey) as { move?: number; dismiss?: boolean } | undefined;
            const found = queryAt(state);
            if (!found || !editor.isEditable) return {};
            if (meta?.dismiss) return { dismissed: found.text };
            if (prev.dismissed !== undefined && found.text.startsWith(prev.dismissed)) return { dismissed: prev.dismissed };
            const query = found.text.slice(1);
            // The editor's state isn't this one yet inside `apply`: read the targets from it.
            const targets = filterReferences(query, referenceTargets(editor)).slice(0, LIMIT);
            if (!targets.length) return {};
            const items = targets.map((t) => item(t, found.from, found.to));
            const before = prev.open?.query === query ? prev.open.active : 0;
            const active = (before + (meta?.move ?? 0) + items.length) % items.length;
            return { open: { query, items, active, from: found.from, to: found.to } };
          },
        },
        view: () => ({
          update(view) {
            const open = referenceMenuKey.getState(view.state)?.open;
            if (open !== last) {
              last = open;
              options.onChange(open);
            }
          },
          destroy: () => options.onChange(undefined),
        }),
        props: {
          handleKeyDown(view, event) {
            const open = referenceMenuKey.getState(view.state)?.open;
            if (!open || event.isComposing) return false;
            const move = { ArrowDown: 1, ArrowUp: -1 }[event.key];
            if (move) {
              view.dispatch(view.state.tr.setMeta(referenceMenuKey, { move }));
              return true;
            }
            if (event.key === "Escape") {
              view.dispatch(view.state.tr.setMeta(referenceMenuKey, { dismiss: true }));
              return true;
            }
            if (event.key === "Enter" || event.key === "Tab") {
              run(editor, open);
              return true;
            }
            return false;
          },
          attributes(state): Record<string, string> {
            const open = referenceMenuKey.getState(state)?.open;
            if (!open) return {};
            return {
              "aria-expanded": "true",
              "aria-controls": options.listboxId,
              "aria-activedescendant": `${options.listboxId}-${open.active}`,
            };
          },
        },
      }),
    ];
  },
});
