/** Slash menu filtering (the plugin itself is covered by the web smoke test). */
import { describe, expect, test } from "bun:test";
import { SLASH_ITEMS, type TemplateAttr, filterSlashItems, templateFunctionItem, templateWithImport } from "../src/slash";

const ids = (query: string) => filterSlashItems(query).map((item) => item.id);

describe("slash menu filter", () => {
  test("should_list_every_item_when_query_is_empty", () => {
    expect(ids("")).toEqual(SLASH_ITEMS.map((item) => item.id));
  });

  test("should_match_labels_ids_and_keywords_case_insensitively", () => {
    expect(ids("HEAD")).toEqual(["h1", "h2", "h3"]);
    expect(ids("todo")).toEqual(["task"]);
    expect(ids("equation")).toEqual(["math"]);
  });

  test("should_require_every_word_when_query_has_several", () => {
    expect(ids("heading 2")).toEqual(["h2"]);
    expect(ids("list numbered")).toEqual(["numbered"]);
  });

  test("should_return_nothing_when_no_item_matches", () => {
    expect(ids("zzz")).toEqual([]);
  });
});

describe("template functions", () => {
  const template: TemplateAttr = { package: "@preview/demo:0.1.0", items: ["conf"], name: "conf", args: [] };

  test("should_add_function_to_imports_when_missing", () => {
    expect(templateWithImport(template, "theorem")?.items).toEqual(["conf", "theorem"]);
  });

  test("should_import_template_function_too_when_items_are_empty", () => {
    expect(templateWithImport({ ...template, items: [] }, "theorem")?.items).toEqual(["conf", "theorem"]);
  });

  test("should_leave_imports_alone_when_already_imported", () => {
    expect(templateWithImport(template, "conf")).toBeUndefined();
    expect(templateWithImport({ ...template, items: ["*"] }, "theorem")).toBeUndefined();
  });

  test("should_share_id_with_used_function_items_so_they_deduplicate", () => {
    expect(templateFunctionItem({ name: "f", docs: null, params: [] }).id).toBe("fn:f");
  });

  test("should_match_the_first_line_of_the_docs", () => {
    const thm = templateFunctionItem({ name: "thm", docs: "A theorem box.\nMore.", params: [] });
    expect(filterSlashItems("theorem box", [thm])).toEqual([thm]);
    expect(filterSlashItems("more", [thm])).toEqual([]);
  });
});
