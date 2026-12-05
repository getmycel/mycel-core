/** Sources added in the app: BibTeX text, keys, DOIs and the bibliography's files. */
import { describe, expect, test } from "bun:test";
import { getSchema } from "@tiptap/core";
import { Node as PmNode } from "@tiptap/pm/model";
import { bibliographyFiles, citationKey, findDoi, formatBibtex, freeKey, pastedEntries } from "../src/bibtex";
import { parseBibtex } from "../src/references";
import { mycelExtensions } from "../src/schema";

const schema = getSchema(mycelExtensions());

describe("formatBibtex", () => {
  test("should_write_one_field_per_line_and_leave_out_empty_ones", () => {
    const text = formatBibtex("haug2023", {
      type: "article",
      fields: [
        ["author", "Haug, Martin and Mädje, Laurenz"],
        ["title", "Typst:  a {new} typesetter"],
        ["journal", ""],
        ["year", "2023"],
      ],
    });
    expect(text).toBe(
      "@article{haug2023,\n  author = {Haug, Martin and Mädje, Laurenz},\n  title = {Typst: a {new} typesetter},\n  year = {2023},\n}",
    );
    expect(parseBibtex(text)).toEqual([{ key: "haug2023", kind: "citation", text: "Haug & Mädje, 2023", detail: "Typst: a new typesetter" }]);
  });

  test("should_drop_unpaired_braces_and_number_months", () => {
    const text = formatBibtex("k", { type: "misc", fields: [["title", "a } b"], ["month", "May"]] });
    expect(text).toBe("@misc{k,\n  title = {a  b},\n  month = {5},\n}");
  });
});

describe("keys", () => {
  test("should_add_the_first_free_suffix", () => {
    expect(freeKey("smith2020", new Set())).toBe("smith2020");
    expect(freeKey("smith2020", new Set(["smith2020", "smith2020b"]))).toBe("smith2020c");
  });

  test("should_build_keys_from_the_first_author_and_year", () => {
    const taken = new Set(["roussou2019"]);
    expect(citationKey("Roussou, Maria and Perry, Sara", "2019", "", taken)).toBe("roussou2019b");
    expect(citationKey("Ève Ångström\nBo Li", "c. 2001", "", new Set())).toBe("angstrom2001");
    expect(citationKey("", "", "The Typst handbook", new Set())).toBe("typst");
  });
});

describe("pastedEntries", () => {
  test("should_rewrite_single_line_exports_with_free_keys", () => {
    const pasted =
      " @inproceedings{Roussou_2019, title={Transformation through Provocation?}, author={Roussou, Maria and Perry, Sara}, year={2019}, month=May, pages={1–13} }\n@misc{Roussou_2019, title={Other}}";
    const entries = pastedEntries(pasted, new Set());
    expect(entries.map((e) => e.key)).toEqual(["Roussou_2019", "Roussou_2019b"]);
    expect(entries[0].text).toBe(
      "@inproceedings{Roussou_2019,\n  title = {Transformation through Provocation?},\n  author = {Roussou, Maria and Perry, Sara},\n  year = {2019},\n  month = {5},\n  pages = {1–13},\n}",
    );
  });

  test("should_find_nothing_in_text_without_entries", () => {
    expect(pastedEntries("just words", new Set())).toEqual([]);
  });
});

describe("findDoi", () => {
  test("should_find_dois_in_links_and_text", () => {
    expect(findDoi("https://doi.org/10.1145/3290605.3300857.")).toBe("10.1145/3290605.3300857");
    expect(findDoi("doi:10.1000/xyz(1)")).toBe("10.1000/xyz(1)");
    expect(findDoi("(see 10.1000/abc).")).toBe("10.1000/abc");
    expect(findDoi("no doi here")).toBeUndefined();
  });
});

describe("bibliographyFiles", () => {
  const doc = (json: object) => PmNode.fromJSON(schema, json);

  test("should_read_blocks_raw_typst_and_template_arguments", () => {
    expect(
      bibliographyFiles(
        doc({ type: "doc", content: [{ type: "functionBlock", attrs: { name: "bibliography", args: [{ name: null, value: '"./refs.bib"' }] } }] }),
      ),
    ).toEqual(["refs.bib"]);
    expect(
      bibliographyFiles(doc({ type: "doc", content: [{ type: "rawTypst", attrs: { source: '#bibliography(("a.bib", "/b.yml"))' } }] })),
    ).toEqual(["a.bib", "b.yml"]);
    expect(
      bibliographyFiles(
        doc({
          type: "doc",
          attrs: { template: { package: "@preview/charged-ieee:0.1.4", items: ["ieee"], name: "ieee", args: [{ name: "bibliography", value: 'bibliography("refs.bib")' }] } },
          content: [{ type: "paragraph" }],
        }),
      ),
    ).toEqual(["refs.bib"]);
  });

  test("should_say_when_nothing_calls_it", () => {
    expect(bibliographyFiles(doc({ type: "doc", content: [{ type: "paragraph" }] }))).toBeUndefined();
  });
});
