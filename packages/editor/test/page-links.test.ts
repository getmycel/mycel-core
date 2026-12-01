/** Page links and backlinks: finding links and reference uses (the plugins are covered by the web smoke test). */
import { describe, expect, test } from "bun:test";
import { getSchema, type JSONContent } from "@tiptap/core";
import { Node as PmNode } from "@tiptap/pm/model";
import { filterPages, pageLinkHref, pageLinkId, pageLinksInDoc } from "../src/page-links";
import { referenceUses } from "../src/references";
import { mycelExtensions } from "../src/schema";

const schema = getSchema(mycelExtensions());
const text = (t: string, marks?: JSONContent["marks"]): JSONContent => ({ type: "text", text: t, ...(marks ? { marks } : {}) });
const raw = (source: string): JSONContent => ({ type: "rawInline", attrs: { source } });
const link = (id: string) => ({ type: "link", attrs: { href: pageLinkHref(id) } });
const docOf = (...content: JSONContent[]) => PmNode.fromJSON(schema, { type: "doc", content });

describe("page link hrefs", () => {
  test("should_round_trip_a_page_id", () => {
    expect(pageLinkHref("abc-1")).toBe("mycel://page/abc-1");
    expect(pageLinkId(pageLinkHref("abc-1"))).toBe("abc-1");
  });

  test("should_ignore_other_links", () => {
    expect([pageLinkId("https://typst.app"), pageLinkId("mycel://page/"), pageLinkId(null)]).toEqual([undefined, undefined, undefined]);
  });

  test("should_keep_the_href_when_rendering_the_link_mark", () => {
    // Tiptap's Link strips hrefs with unknown schemes; `mycel` is allowed.
    const mark = schema.mark("link", { href: pageLinkHref("p1") });
    const spec = schema.marks.link.spec.toDOM?.(mark, true) as [string, Record<string, string>, number];
    expect(spec[1].href).toBe("mycel://page/p1");
  });
});

describe("pageLinksInDoc", () => {
  test("should_find_links_in_order_and_join_adjacent_runs", () => {
    const doc = docOf(
      { type: "paragraph", content: [text("See "), text("Plan", [link("a")]), text(" v2", [link("a"), { type: "bold" }]), text(" and "), text("web", [{ type: "link", attrs: { href: "https://x.org" } }])] },
      { type: "bulletList", content: [{ type: "listItem", content: [{ type: "paragraph", content: [text("Notes", [link("b")])] }] }] },
    );
    const links = pageLinksInDoc(doc);
    expect(links.map((l) => [l.id, doc.textBetween(l.from, l.to)])).toEqual([
      ["a", "Plan v2"],
      ["b", "Notes"],
    ]);
  });
});

describe("filterPages", () => {
  const pages = [
    { id: "1", title: "Meeting notes", location: "Work" },
    { id: "2", title: "Notes on Typst" },
    { id: "3", title: "Thesis", location: "Work / School" },
  ];

  test("should_match_every_word_in_title_or_location", () => {
    expect(filterPages("work notes", pages).map((p) => p.id)).toEqual(["1"]);
    expect(filterPages("school", pages).map((p) => p.id)).toEqual(["3"]);
  });

  test("should_put_titles_starting_with_the_query_first", () => {
    expect(filterPages("notes", pages).map((p) => p.id)).toEqual(["2", "1"]);
    expect(filterPages("", pages)).toHaveLength(3);
  });
});

describe("referenceUses", () => {
  test("should_list_each_use_with_its_section_and_preceding_text", () => {
    const doc = docOf(
      { type: "heading", attrs: { level: 1, label: "<intro>" }, content: [text("Introduction")] },
      { type: "paragraph", content: [text("As argued by "), raw("@westerman2014"), text(" and in "), raw("@method")] },
      { type: "heading", attrs: { level: 1, label: "<method>" }, content: [text("Method")] },
      { type: "bulletList", content: [{ type: "listItem", content: [{ type: "paragraph", content: [text("Again "), raw("@westerman2014[p. 4]")] }] }] },
    );
    const uses = referenceUses(doc);
    expect([...uses.keys()]).toEqual(["westerman2014", "method"]);
    expect(uses.get("westerman2014")).toEqual([
      { path: [1], index: 0, section: "Introduction", before: "As argued by " },
      { path: [3, 0, 0], index: 0, section: "Method", before: "Again " },
    ]);
    // Other references before it read as their source.
    expect(uses.get("method")?.[0]).toMatchObject({ path: [1], index: 1, before: "As argued by @westerman2014 and in " });
  });

  test("should_shorten_long_text_before_a_reference", () => {
    const doc = docOf({ type: "paragraph", content: [text("x".repeat(100)), raw("@a")] });
    expect(referenceUses(doc).get("a")?.[0]?.before).toBe(`…${"x".repeat(60)}`);
  });
});
