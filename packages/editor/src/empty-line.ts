/**
 * Marks the empty paragraph holding the caret (`is-empty-line`), so the app
 * can hint at what to type there. Only that one: the document always ends
 * with an empty paragraph, and a hint on it while the caret is elsewhere is
 * noise (and a pseudo-element there upset line-start selection in Chromium).
 */
import { Extension } from "@tiptap/core";
import { Plugin, PluginKey } from "@tiptap/pm/state";
import { Decoration, DecorationSet } from "@tiptap/pm/view";

const emptyLineKey = new PluginKey("mycelEmptyLine");

export const EmptyLineHint = Extension.create({
  name: "mycelEmptyLine",
  addProseMirrorPlugins() {
    return [
      new Plugin({
        key: emptyLineKey,
        props: {
          decorations(state) {
            const { selection } = state;
            if (!selection.empty) return null;
            const { $from } = selection;
            const block = $from.parent;
            if (block.type.name !== "paragraph" || block.content.size > 0 || $from.depth === 0) return null;
            // The block menu the hint points at is off in table cells.
            if ($from.depth > 1 && $from.node(-1).type.spec.tableRole) return null;
            const start = $from.before();
            return DecorationSet.create(state.doc, [Decoration.node(start, start + block.nodeSize, { class: "is-empty-line" })]);
          },
        },
      }),
    ];
  },
});
