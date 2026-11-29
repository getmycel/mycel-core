/** Slash menu filtering (the plugin itself is covered by the web smoke test). */
import { describe, expect, test } from "bun:test";
import { SLASH_ITEMS, filterSlashItems } from "../src/slash";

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
