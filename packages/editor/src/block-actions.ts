/**
 * Whole-block commands for the editor's context menu: find the block under
 * a position, then delete it, duplicate it or open the block menu below it.
 * A list item counts as a block of its own; everything else is the
 * top-level block (a quote or a table as a whole).
 */
import type { Node as PmNode } from "@tiptap/pm/model";
import { type EditorState, TextSelection, type Transaction } from "@tiptap/pm/state";

/** A block's range in the document. */
export interface BlockRange {
  from: number;
  to: number;
  node: PmNode;
}

const ITEMS = new Set(["listItem", "taskItem"]);

/** The list item or top-level block at `pos`. */
export function blockAt(doc: PmNode, pos: number): BlockRange | undefined {
  if (!doc.childCount) return undefined;
  const at = Math.max(0, Math.min(pos, doc.content.size));
  const $pos = doc.resolve(at);
  for (let depth = $pos.depth; depth > 0; depth--) {
    if (ITEMS.has($pos.node(depth).type.name)) {
      return { from: $pos.before(depth), to: $pos.after(depth), node: $pos.node(depth) };
    }
  }
  if ($pos.depth > 0) return { from: $pos.before(1), to: $pos.after(1), node: $pos.node(1) };
  // Between top-level blocks (an atom such as math reports the position before it).
  const index = Math.min($pos.index(0), doc.childCount - 1);
  let from = 0;
  for (let i = 0; i < index; i++) from += doc.child(i).nodeSize;
  const node = doc.child(index);
  return { from, to: from + node.nodeSize, node };
}

/** The top-level block at `pos` (the whole list for a list item). */
export function topBlockAt(doc: PmNode, pos: number): BlockRange | undefined {
  const block = blockAt(doc, pos);
  if (!block) return undefined;
  const $from = doc.resolve(block.from);
  if ($from.depth === 0) return block;
  return { from: $from.before(1), to: $from.after(1), node: $from.node(1) };
}

/** Removes the block at `pos`; a list left empty goes with its last item. */
export function deleteBlock(state: EditorState, pos: number): Transaction | undefined {
  const block = blockAt(state.doc, pos);
  if (!block) return undefined;
  const tr = state.tr.deleteRange(block.from, block.to);
  return tr.scrollIntoView();
}

/** Inserts a copy of the block at `pos` right after it. */
export function duplicateBlock(state: EditorState, pos: number): Transaction | undefined {
  const block = blockAt(state.doc, pos);
  if (!block) return undefined;
  const tr = state.tr.insert(block.to, block.node.copy(block.node.content));
  return tr.setSelection(TextSelection.near(tr.doc.resolve(block.to + 1))).scrollIntoView();
}

/**
 * Adds a paragraph holding `/` after the top-level block at `pos`, with the
 * cursor after it, which opens the block menu (`SlashMenu`) right there.
 */
export function insertBlockBelow(state: EditorState, pos: number): Transaction | undefined {
  const block = topBlockAt(state.doc, pos);
  const paragraph = state.schema.nodes.paragraph;
  if (!block || !paragraph) return undefined;
  const tr = state.tr.insert(block.to, paragraph.create(null, state.schema.text("/")));
  return tr.setSelection(TextSelection.create(tr.doc, block.to + 2)).scrollIntoView();
}
