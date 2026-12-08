/**
 * Tables: Tiptap's table nodes, shaped like the Rust model's `table` block
 * (`crates/doc-model/src/import/table.rs`).
 *
 * - `columns`: the call's `columns:`, a count or an array of track sizes as
 *   Typst code. The serializer takes the count from the rows, so adding or
 *   removing a column only has to keep listed track sizes in step
 *   (`addColumn`, `deleteColumn` below).
 * - `args`: the call's other named arguments (`stroke`, `inset`, ..) as
 *   `[{ name, value }]`, kept verbatim.
 * - Cells hold paragraphs only: what a Typst cell `[..]` holds here.
 * - Leading rows of `tableHeader` cells are the `table.header(..)`.
 */
import { type Editor, InputRule, type JSONContent } from "@tiptap/core";
import type { Node as PmNode, ResolvedPos } from "@tiptap/pm/model";
import { type EditorState, TextSelection, type Transaction } from "@tiptap/pm/state";
import {
  CellSelection,
  TableMap,
  addColumnAfter,
  addColumnBefore,
  addRowAfter,
  addRowBefore,
  deleteColumn,
  deleteRow,
  deleteTable,
  selectedRect,
  toggleHeaderRow,
} from "@tiptap/pm/tables";
import { Table, TableCell, TableHeader, TableRow } from "@tiptap/extension-table";

/** An attribute kept as JSON in a `data-` attribute, so copy and paste keep it. */
function jsonAttribute(name: string) {
  return {
    default: null,
    parseHTML: (element: HTMLElement) => {
      const value = element.getAttribute(`data-${name}`);
      if (value == null) return null;
      try {
        return JSON.parse(value) as unknown;
      } catch {
        return null;
      }
    },
    renderHTML: (attributes: Record<string, unknown>) =>
      attributes[name] == null ? {} : { [`data-${name}`]: JSON.stringify(attributes[name]) },
  };
}

export const MycelTable = Table.extend({
  addAttributes() {
    return { ...this.parent?.(), columns: jsonAttribute("columns"), args: jsonAttribute("args") };
  },
}).configure({
  // Typst sizes columns itself (`columns:`); a dragged pixel width has no
  // place in the source.
  resizable: false,
  allowTableNodeSelection: false,
});

export const MycelTableRow = TableRow;
export const MycelTableCell = TableCell.extend({ content: "paragraph+" });
export const MycelTableHeader = TableHeader.extend({ content: "paragraph+" });

/** A new table: `rows` × `cols` empty cells, the first row a header. */
export function newTable(rows = 3, cols = 3): JSONContent {
  const cell = (type: string): JSONContent => ({ type, content: [{ type: "paragraph" }] });
  return {
    type: "table",
    attrs: { columns: cols },
    content: Array.from({ length: rows }, (_, r) => ({
      type: "tableRow",
      content: Array.from({ length: cols }, () => cell(r === 0 ? "tableHeader" : "tableCell")),
    })),
  };
}

/** The table around `pos`, with its position. */
export function tableAt(doc: PmNode, pos: number): { node: PmNode; pos: number } | undefined {
  const $pos = doc.resolve(Math.min(Math.max(pos, 0), doc.content.size));
  for (let depth = $pos.depth; depth > 0; depth--) {
    const node = $pos.node(depth);
    if (node.type.name === "table") return { node, pos: $pos.before(depth) };
  }
  return undefined;
}

/** Whether `$pos` is inside a table cell. */
export function inTableCell($pos: ResolvedPos): boolean {
  for (let depth = $pos.depth; depth > 0; depth--) {
    if ($pos.node(depth).type.spec.tableRole?.includes("cell")) return true;
  }
  return false;
}

/**
 * `rules`, doing nothing inside table cells. They insert a block (`---`, `$$ `)
 * a cell can't hold, which would split the table around it; there the typed
 * text stays text.
 */
export function outsideTableCells(rules: readonly InputRule[]): InputRule[] {
  return rules.map(
    (rule) =>
      new InputRule({
        find: rule.find,
        undoable: rule.undoable,
        handler: (props) => (inTableCell(props.state.doc.resolve(props.range.from)) ? null : rule.handler(props)),
      }),
  );
}

/** Whether the caret (or a cell selection) is in a table. */
export function inTable(state: EditorState): boolean {
  return state.selection instanceof CellSelection || tableAt(state.doc, state.selection.from) !== undefined;
}

/** Whether the table's first row is its header. */
export function hasHeaderRow(state: EditorState): boolean {
  const table = tableAt(state.doc, state.selection.from);
  const first = table?.node.firstChild;
  return !!first && first.childCount > 0 && [...Array(first.childCount).keys()].every((i) => first.child(i).type.name === "tableHeader");
}

type Command = (state: EditorState, dispatch?: (tr: Transaction) => void) => boolean;

/**
 * `command` (a prosemirror-tables column command), then `columns` kept in
 * step: listed track sizes get `auto` at a new column's index or lose a
 * deleted column's, and a count becomes the new count. (The serializer
 * counts the rows either way; this keeps the block equal to what the source
 * imports as.)
 */
function withTracks(command: Command, change: (tracks: string[], left: number, right: number) => string[]): Command {
  return (state, dispatch) => {
    if (!inTable(state)) return false;
    if (!dispatch) return command(state);
    const rect = selectedRect(state);
    let tr: Transaction | undefined;
    const ran = command(state, (t) => (tr = t));
    if (!ran || !tr) return ran;
    const table = tableAt(tr.doc, tr.mapping.map(rect.tableStart));
    if (table) {
      const tracks = rect.table.attrs.columns;
      const next = Array.isArray(tracks)
        ? change(tracks.map(String), rect.left, rect.right)
        : TableMap.get(table.node).width;
      tr.setNodeAttribute(table.pos, "columns", next);
    }
    dispatch(tr);
    return true;
  };
}

/** Table commands, named for the editor's menus. Each is a ProseMirror command. */
export const tableCommands = {
  addRowBefore: addRowBefore as Command,
  addRowAfter: addRowAfter as Command,
  deleteRow: deleteRow as Command,
  addColumnBefore: withTracks(addColumnBefore, (t, left) => [...t.slice(0, left), "auto", ...t.slice(left)]),
  addColumnAfter: withTracks(addColumnAfter, (t, _left, right) => [...t.slice(0, right), "auto", ...t.slice(right)]),
  deleteColumn: withTracks(deleteColumn, (t, left, right) => [...t.slice(0, left), ...t.slice(right)]),
  toggleHeaderRow: toggleHeaderRow as Command,
  deleteTable: deleteTable as Command,
} satisfies Record<string, Command>;

export type TableCommand = keyof typeof tableCommands;

/** Whether `source` is a `#table(..)` call, one that may open as a table block. */
export function isTableCall(source: string): boolean {
  return /^#?table\(/.test(source.trimStart());
}

/**
 * Opens a rendered `#table(..)` (a function block or raw Typst block at
 * `pos`, still `node`) as a table block: imports `source` with the host's
 * parser (`TypstCode`'s `parse`) and puts the table in the block's place,
 * caret in its first cell. Resolves `false`, changing nothing, when there's no
 * parser, the import isn't one table (a call the block can't hold stays
 * source), or the document moved on meanwhile.
 */
export async function openTableAsBlocks(editor: Editor, pos: number, node: PmNode, source: string): Promise<boolean> {
  const parse = editor.extensionManager.extensions.find((e) => e.name === "mycelTypstCode")?.options?.parse as
    | ((source: string) => Promise<JSONContent | null>)
    | null
    | undefined;
  if (!parse || !isTableCall(source)) return false;
  const parsed = await parse(source.trimStart().startsWith("#") ? source : `#${source}`).catch(() => null);
  if (editor.isDestroyed || !parsed) return false;
  const tr = tableConversion(editor.state, pos, node, parsed);
  if (!tr) return false;
  editor.view.dispatch(tr.scrollIntoView());
  editor.view.focus();
  return true;
}

/**
 * A transaction putting the table `parsed` holds in the place of `node` at
 * `pos`, caret in its first cell; `null` when `parsed` isn't exactly one
 * table or the block at `pos` is no longer `node`. The block keeps its id,
 * its `tight` and its label (or takes the one written with the call).
 */
export function tableConversion(state: EditorState, pos: number, node: PmNode, parsed: JSONContent): Transaction | null {
  const blocks = parsed.content ?? [];
  if (blocks.length !== 1 || blocks[0]?.type !== "table") return null;
  if (state.doc.nodeAt(pos) !== node) return null;
  let table: PmNode;
  try {
    table = state.schema.nodeFromJSON(blocks[0]);
    table.check();
  } catch {
    return null;
  }
  const { id, tight, label } = node.attrs as Record<string, unknown>;
  table = table.type.create({ ...table.attrs, id, tight, label: label ?? table.attrs.label }, table.content);
  const tr = state.tr.replaceWith(pos, pos + node.nodeSize, table);
  return tr.setSelection(TextSelection.near(tr.doc.resolve(pos + 1)));
}
