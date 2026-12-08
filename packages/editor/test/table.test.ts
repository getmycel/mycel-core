/** Table blocks: schema, column commands keeping `columns` in step, helpers. */
import { describe, expect, test } from "bun:test";
import { getSchema } from "@tiptap/core";
import { Node as PmNode } from "@tiptap/pm/model";
import { EditorState, TextSelection, type Transaction } from "@tiptap/pm/state";
import { mycelExtensions } from "../src/schema";
import { hasHeaderRow, inTable, isTableCall, newTable, tableAt, tableCommands, tableConversion } from "../src/table";

const schema = getSchema(mycelExtensions());
const para = { type: "paragraph", content: [{ type: "text", text: "before" }] };

/** A state with a 2×2 table (`columns` as given), caret in the cell at `row`, `col`. */
function stateWith(columns: unknown, row = 1, col = 0): EditorState {
  const table = newTable(2, 2);
  table.attrs = { columns };
  const doc = PmNode.fromJSON(schema, { type: "doc", content: [para, table] });
  doc.check();
  let pos = -1;
  let seen = 0;
  doc.descendants((node, at) => {
    if (pos < 0 && node.type.spec.tableRole?.includes("cell")) {
      if (seen === row * 2 + col) pos = at + 2;
      seen++;
    }
    return pos < 0;
  });
  return EditorState.create({ schema, doc, selection: TextSelection.create(doc, pos) });
}

function run(state: EditorState, command: keyof typeof tableCommands): EditorState {
  let tr: Transaction | undefined;
  expect(tableCommands[command](state, (t) => (tr = t))).toBe(true);
  return state.apply(tr as Transaction);
}

const tableOf = (state: EditorState) => tableAt(state.doc, state.selection.from)?.node;

describe("table schema", () => {
  test("should_accept_a_new_table_with_a_header_row", () => {
    const state = stateWith(2);
    expect(tableOf(state)?.childCount).toBe(2);
    expect(hasHeaderRow(stateWith(2, 0, 0))).toBe(true);
  });

  test("should_refuse_a_heading_inside_a_cell", () => {
    const bad = newTable(1, 1);
    bad.content = [{ type: "tableRow", content: [{ type: "tableCell", content: [{ type: "heading", attrs: { level: 1 } }] }] }];
    expect(() => PmNode.fromJSON(schema, { type: "doc", content: [bad] }).check()).toThrow();
  });
});

describe("column commands", () => {
  test("should_insert_an_auto_track_where_a_column_is_added", () => {
    const after = run(stateWith(["1fr", "2fr"], 1, 0), "addColumnAfter");
    expect(tableOf(after)?.attrs.columns).toEqual(["1fr", "auto", "2fr"]);
  });

  test("should_insert_an_auto_track_before_the_caret_column", () => {
    const after = run(stateWith(["1fr", "2fr"], 1, 0), "addColumnBefore");
    expect(tableOf(after)?.attrs.columns).toEqual(["auto", "1fr", "2fr"]);
  });

  test("should_drop_the_deleted_column_track", () => {
    const after = run(stateWith(["1fr", "2fr"], 1, 1), "deleteColumn");
    expect(tableOf(after)?.attrs.columns).toEqual(["1fr"]);
  });

  test("should_update_a_column_count", () => {
    const after = run(stateWith(2), "addColumnAfter");
    expect(tableOf(after)?.attrs.columns).toBe(3);
  });

  test("should_add_rows_without_touching_columns", () => {
    const after = run(stateWith(["1fr", "2fr"]), "addRowAfter");
    expect(tableOf(after)?.childCount).toBe(3);
    expect(tableOf(after)?.attrs.columns).toEqual(["1fr", "2fr"]);
  });

  test("should_turn_the_header_row_off_and_on", () => {
    const off = run(stateWith(2, 0, 0), "toggleHeaderRow");
    expect(hasHeaderRow(off)).toBe(false);
    expect(hasHeaderRow(run(off, "toggleHeaderRow"))).toBe(true);
  });

  test("should_not_run_outside_a_table", () => {
    const doc = PmNode.fromJSON(schema, { type: "doc", content: [para] });
    const state = EditorState.create({ schema, doc });
    expect(inTable(state)).toBe(false);
    expect(tableCommands.addColumnAfter(state)).toBe(false);
  });
});

describe("isTableCall", () => {
  test("should_match_a_table_call_with_or_without_the_hash", () => {
    expect(isTableCall("#table(columns: 2)")).toBe(true);
    expect(isTableCall("table(\n  columns: 2,\n)")).toBe(true);
  });

  test("should_not_match_other_calls", () => {
    expect(isTableCall("#figure(table(columns: 2))")).toBe(false);
    expect(isTableCall("#tablex(columns: 2)")).toBe(false);
  });
});

describe("tableConversion", () => {
  const call = { type: "functionBlock", attrs: { id: "b1", name: "table", args: [{ name: "columns", value: "2" }] } };
  const stateOf = () => {
    const doc = PmNode.fromJSON(schema, { type: "doc", content: [para, call] });
    return EditorState.create({ schema, doc });
  };
  const parsedTable = (attrs: Record<string, unknown> = {}) => {
    const table = newTable(1, 2);
    table.attrs = { columns: 2, ...attrs };
    return { type: "doc", content: [table] };
  };

  test("should_put_the_table_in_the_blocks_place_keeping_its_id", () => {
    const state = stateOf();
    const pos = state.doc.child(0).nodeSize;
    const tr = tableConversion(state, pos, state.doc.child(1), parsedTable());
    const table = tr?.doc.child(1);
    expect(table?.type.name).toBe("table");
    expect(table?.attrs.id).toBe("b1");
    // The caret lands in the first cell.
    expect(tr?.selection.$from.parent.type.name).toBe("paragraph");
    expect(tr?.selection.$from.node(-1).type.name).toBe("tableHeader");
  });

  test("should_keep_the_label_written_with_the_call", () => {
    const state = stateOf();
    const pos = state.doc.child(0).nodeSize;
    const tr = tableConversion(state, pos, state.doc.child(1), parsedTable({ label: "<t>" }));
    expect(tr?.doc.child(1).attrs.label).toBe("<t>");
  });

  test("should_refuse_when_the_import_is_not_one_table", () => {
    const state = stateOf();
    const pos = state.doc.child(0).nodeSize;
    expect(tableConversion(state, pos, state.doc.child(1), { type: "doc", content: [call] })).toBeNull();
    expect(tableConversion(state, pos, state.doc.child(0), parsedTable())).toBeNull();
  });
});
