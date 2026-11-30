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

/** Above this many cells (source × text characters), alignment falls back to a greedy match. */
const MAX_ALIGN_CELLS = 4_000_000;

/**
 * How many characters of a block's plain `text` come before the end of
 * `sourcePrefix`, the block's Typst source up to a point. Markup (`*`, `= `,
 * `\` escapes, `~` for a no-break space) has no counterpart in the text, so
 * the two are aligned by their longest common subsequence; the answer is the
 * shortest text prefix that already holds the whole alignment.
 */
export function textOffsetFromSource(sourcePrefix: string, text: string): number {
  const src = [...sourcePrefix];
  const txt = [...text];
  if (src.length * txt.length > MAX_ALIGN_CELLS) {
    let j = 0;
    for (const c of src) if (j < txt.length && c === txt[j]) j++;
    return j;
  }
  // row[j]: longest common subsequence of the source so far and txt[..j].
  let row = new Array<number>(txt.length + 1).fill(0);
  for (const c of src) {
    const next = new Array<number>(txt.length + 1).fill(0);
    for (let j = 1; j <= txt.length; j++) {
      next[j] = c === txt[j - 1] ? row[j - 1] + 1 : Math.max(row[j], next[j - 1]);
    }
    row = next;
  }
  const best = row[txt.length];
  return row.findIndex((length) => length === best);
}

/**
 * The document position `offset` characters into the text of the textblock
 * whose content starts at `contentStart`. Inline atoms (math) take no text.
 */
function posAtTextOffset(block: PmNode, contentStart: number, offset: number): number {
  let pos = contentStart;
  let remaining = offset;
  for (let i = 0; i < block.childCount; i++) {
    const child = block.child(i);
    if (child.isText) {
      const length = [...(child.text ?? "")].length;
      if (remaining <= length) return pos + [...(child.text ?? "")].slice(0, remaining).join("").length;
      remaining -= length;
    }
    pos += child.nodeSize;
  }
  return pos;
}

/**
 * The caret position for a click in the block at `pos`, given the block's
 * Typst source up to the clicked point: in its own text for a textblock, in
 * its first paragraph for a list item. `undefined` when the block has no
 * such text.
 */
export function caretInBlock(doc: PmNode, pos: number, sourcePrefix: string): number | undefined {
  let node = doc.nodeAt(pos);
  let contentStart = pos + 1;
  if (node && !node.isTextblock && node.firstChild?.isTextblock) {
    node = node.firstChild;
    contentStart += 1;
  }
  if (!node?.isTextblock) return undefined;
  return posAtTextOffset(node, contentStart, textOffsetFromSource(sourcePrefix, node.textContent));
}

/**
 * Select the block at `path` and focus the editor without scrolling, so the
 * caller can scroll smoothly and highlight afterwards. Given the block's
 * source up to a clicked point, the caret goes to the matching character.
 * Returns the block's position and DOM element, or `null` when the path is
 * stale.
 */
export function revealBlock(
  editor: Editor,
  path: readonly number[],
  sourcePrefix?: string,
): { pos: number; dom: HTMLElement } | null {
  const { state, view } = editor;
  const pos = posAtPath(state.doc, path);
  if (pos === undefined) return null;
  const caret = sourcePrefix === undefined ? undefined : caretInBlock(state.doc, pos, sourcePrefix);
  const selection =
    caret === undefined ? blockSelection(state.doc, pos) : TextSelection.create(state.doc, caret);
  view.dispatch(state.tr.setSelection(selection));
  // ProseMirror focuses with `preventScroll`.
  view.focus();
  const dom = view.nodeDOM(pos);
  return dom instanceof HTMLElement ? { pos, dom } : null;
}

/** Where the caret is, for finding it in the preview (`cursorOffset` in `@mycel/engine`). */
export interface CaretLocation {
  /** Child indices from the root down to the caret's textblock (or the selected node). */
  path: number[];
  /** The textblock's text before the caret; empty for a selected node. */
  text: string;
}

/**
 * The editor caret as a block path and the text before it in its textblock.
 * For a node selection (math, raw Typst) the path ends at the node.
 */
export function caretLocation(selection: Selection): CaretLocation {
  // A node selection's head is after the node; its start is before it.
  const $pos = selection instanceof NodeSelection ? selection.$from : selection.$head;
  const path: number[] = [];
  for (let depth = 0; depth < $pos.depth; depth++) path.push($pos.index(depth));
  if (selection instanceof NodeSelection) {
    path.push($pos.index($pos.depth));
    return { path, text: "" };
  }
  const text = $pos.parent.isTextblock ? $pos.parent.textBetween(0, $pos.parentOffset, undefined, "") : "";
  return { path, text };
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
