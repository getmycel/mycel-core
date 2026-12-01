/**
 * Reference menu: typing `@` (at the start of a word) opens a filterable
 * list of the bibliography's entries and the document's labels; choosing one
 * inserts the reference (`@key`, a raw inline node). Escape keeps a literal
 * `@`.
 *
 * It reports the same state shape as the block menu (`SlashMenuState`), so a
 * host can show both with one popup; each item removes the `@query` itself.
 */
import { Extension } from "@tiptap/core";
import { type EditorState, PluginKey } from "@tiptap/pm/state";
import { referenceTargets, type ReferenceTarget } from "./references";
import type { SlashItem } from "./slash";
import { type TriggerMatch, type TriggerMenuOptions, textBeforeCaret, triggerMenuPlugin } from "./trigger-menu";

export const referenceMenuKey = new PluginKey("mycelReferenceMenu");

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
function queryAt(state: EditorState): TriggerMatch | undefined {
  const before = textBeforeCaret(state, 40);
  if (!before) return undefined;
  const match = /(?:^|[\s(])(@[\p{L}\p{N}_:.-]{0,30})$/u.exec(before.text);
  if (!match) return undefined;
  return { text: match[1], query: match[1].slice(1), from: before.pos - match[1].length, to: before.pos };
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
export type ReferenceMenuOptions = TriggerMenuOptions;

/** The reference menu as a Tiptap extension; needs `References` for the bibliography. */
export const ReferenceMenu = Extension.create<ReferenceMenuOptions>({
  name: "mycelReferenceMenu",
  addOptions() {
    return { onChange: () => {}, listboxId: "slash-menu" };
  },
  addProseMirrorPlugins() {
    const { editor, options } = this;
    return [
      // The editor's state isn't the new one yet while the menu updates: targets are read from the editor.
      triggerMenuPlugin(referenceMenuKey, editor, options, queryAt, (found) =>
        filterReferences(found.query, referenceTargets(editor))
          .slice(0, LIMIT)
          .map((t) => item(t, found.from, found.to)),
      ),
    ];
  },
});
