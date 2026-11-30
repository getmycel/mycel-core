/**
 * Click-to-block: find a block from its path in the serialized document
 * (`BlockSpan.path` from `@mycel/engine`), move the editor there and
 * highlight it briefly.
 */
import { type Editor, Extension } from "@tiptap/core";
import type { Node as PmNode } from "@tiptap/pm/model";
import { NodeSelection, Plugin, PluginKey, type Selection, TextSelection } from "@tiptap/pm/state";
import { Decoration, DecorationSet } from "@tiptap/pm/view";

/**
 * The document position just before the block at `path` (child indices from
 * the root), or `undefined` when the path doesn't exist, e.g. because the
 * document changed since it was serialized.
 */
export function posAtPath(doc: PmNode, path: readonly number[]): number | undefined {
  if (path.length === 0) return undefined;
  let node = doc;
  // Position where `node`'s content starts: 0 for the document itself.
  let contentStart = 0;
  let pos = 0;
  for (const index of path) {
    if (index >= node.childCount) return undefined;
    pos = contentStart;
    for (let i = 0; i < index; i++) pos += node.child(i).nodeSize;
    node = node.child(index);
    contentStart = pos + 1;
  }
  return pos;
}

/**
 * The selection for revealing the block at `pos`: the caret at the start of
 * its first text for blocks with text, the whole node for atoms (math, raw
 * Typst), whose node views open on Enter.
 */
export function blockSelection(doc: PmNode, pos: number): Selection {
  const node = doc.nodeAt(pos);
  if (node && (node.isAtom || node.isLeaf)) return NodeSelection.create(doc, pos);
  return TextSelection.near(doc.resolve(pos + 1));
}

/**
 * Select the block at `path` and focus the editor without scrolling, so the
 * caller can scroll smoothly and highlight afterwards. Returns the block's
 * position and DOM element, or `null` when the path is stale.
 */
export function revealBlock(
  editor: Editor,
  path: readonly number[],
): { pos: number; dom: HTMLElement } | null {
  const { state, view } = editor;
  const pos = posAtPath(state.doc, path);
  if (pos === undefined) return null;
  view.dispatch(state.tr.setSelection(blockSelection(state.doc, pos)));
  // ProseMirror focuses with `preventScroll`.
  view.focus();
  const dom = view.nodeDOM(pos);
  return dom instanceof HTMLElement ? { pos, dom } : null;
}

const highlightKey = new PluginKey<DecorationSet>("mycelRevealHighlight");

/** Mark the block at `pos` with the `mycel-revealed` class until the next edit or selection change. */
export function highlightBlock(editor: Editor, pos: number): void {
  editor.view.dispatch(editor.state.tr.setMeta(highlightKey, pos));
}

/**
 * The decoration behind `highlightBlock`. A decoration, not a class set on
 * the DOM, because ProseMirror may redraw the node and drop such a class.
 */
export const RevealHighlight = Extension.create({
  name: "revealHighlight",
  addProseMirrorPlugins() {
    return [
      new Plugin<DecorationSet>({
        key: highlightKey,
        state: {
          init: () => DecorationSet.empty,
          apply(tr, set) {
            const pos: unknown = tr.getMeta(highlightKey);
            if (typeof pos === "number") {
              const node = tr.doc.nodeAt(pos);
              if (!node) return DecorationSet.empty;
              return DecorationSet.create(tr.doc, [
                Decoration.node(pos, pos + node.nodeSize, { class: "mycel-revealed" }),
              ]);
            }
            return tr.docChanged || tr.selectionSet ? DecorationSet.empty : set;
          },
        },
        props: {
          decorations: (state) => highlightKey.getState(state),
        },
      }),
    ];
  },
});
