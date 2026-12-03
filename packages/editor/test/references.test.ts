/** References: `@key` parsing, BibTeX entries and document labels. */
import { describe, expect, test } from "bun:test";
import { getSchema, type JSONContent } from "@tiptap/core";
import { Node as PmNode } from "@tiptap/pm/model";
import { splitBlock } from "@tiptap/pm/commands";
import { EditorState, TextSelection } from "@tiptap/pm/state";
import type { DecorationSet } from "@tiptap/pm/view";
import { HeadingLookExtension, headingLookDecorations, headingNumber, headingStyle, isTintedColor } from "../src/heading-look";
import { documentLabels, parseBibtex, referenceKey, referenceText } from "../src/references";
import { mycelExtensions } from "../src/schema";

const schema = getSchema(mycelExtensions());
const text = (t: string): JSONContent => ({ type: "text", text: t });
const raw = (source: string): JSONContent => ({ type: "rawInline", attrs: { source } });

describe("referenceKey", () => {
  test("should_read_keys_and_supplements", () => {
    expect([referenceKey("@westerman2014"), referenceKey("@verhoef2021[p. 4]"), referenceKey("@fig:a.b")]).toEqual([
      { key: "westerman2014", supplement: null },
      { key: "verhoef2021", supplement: "p. 4" },
      { key: "fig:a.b", supplement: null },
    ]);
  });

  test("should_ignore_other_inline_typst", () => {
    expect([referenceKey("#emph[x]"), referenceKey("<intro>"), referenceKey("@ x")]).toEqual([undefined, undefined, undefined]);
  });
});

describe("parseBibtex", () => {
  const bib = `
@string{acm = "ACM"}
@book{westerman2014,
  author = {Westerman, George and Bonnet, Didier and McAfee, Andrew},
  title = {Leading {Digital}: Turning Technology into Business Transformation},
  year = 2014,
}
@article{verhoef2021, author = "Peter C. Verhoef and Thijs Broekhuizen", title = "Digital transformation", journal = {JBR}, year = {2021}}
@misc{european2020, author = {{European Commission}}, title = {SME definition}, date = {2020-05-01}}
@online{anon, title = {No author here}}
`;
  const entries = parseBibtex(bib);

  test("should_give_author_year_text", () => {
    expect(entries.map((e) => [e.key, e.text])).toEqual([
      ["westerman2014", "Westerman et al., 2014"],
      ["verhoef2021", "Verhoef & Broekhuizen, 2021"],
      ["european2020", "European Commission, 2020"],
      ["anon", "No author here, n.d."],
    ]);
  });

  test("should_keep_the_title_without_braces", () => {
    expect(entries[0].detail).toBe("Leading Digital: Turning Technology into Business Transformation");
  });
});

describe("documentLabels", () => {
  const doc = PmNode.fromJSON(schema, {
    type: "doc",
    content: [
      { type: "heading", attrs: { level: 1, label: "<intro>" }, content: [text("Introduction")] },
      { type: "paragraph", content: [raw("#figure(table(columns: 2)[a][b], caption: [Barriers])"), text(" "), raw("<tab-barriers>")] },
      { type: "rawTypst", attrs: { source: '#figure(\n  image("a.png"),\n  caption: [A chart],\n) <fig-chart>' } },
      { type: "mathBlock", attrs: { src: "x = 1", label: "<eq-one>" } },
      {
        type: "functionBlock",
        attrs: {
          name: "figure",
          hasBody: false,
          label: "<tab-block>",
          args: [{ name: null, value: "table(columns: 2)[a][b]" }, { name: "caption", value: "[Results]" }],
        },
      },
    ],
  });

  test("should_find_headings_figures_tables_and_equations", () => {
    expect(documentLabels(doc).map((t) => [t.key, t.kind, t.text, t.path])).toEqual([
      ["intro", "heading", "Introduction", [0]],
      ["tab-barriers", "table", "Barriers", [1]],
      ["fig-chart", "figure", "A chart", [2]],
      ["eq-one", "equation", "Equation", [3]],
      ["tab-block", "table", "Results", [4]],
    ]);
  });

  test("should_show_unknown_keys_as_written", () => {
    expect(referenceText({ key: "nope", supplement: null, target: undefined })).toBe("@nope");
  });
});

describe("heading looks", () => {
  test("should_keep_the_number_while_the_user_types_ahead_of_the_compile", () => {
    // The editor already has two more letters than the compiled document.
    const doc = PmNode.fromJSON(schema, {
      type: "doc",
      content: [{ type: "heading", attrs: { level: 2 }, content: [{ type: "text", text: "Digital Transformationsss" }] }],
    });
    const numbers = (own?: string) =>
      headingLookDecorations(doc, { headings: [{ path: [0], text: "2.1 Digital Transformations", own, style: null }], bodySize: null })
        .find()
        .map((d) => (d.spec as { key?: string }).key);
    expect(numbers("Digital Transformations")).toEqual(["heading-number-2.1"]);
    // Without the compiled text it compares with the editor's and loses the number.
    expect(numbers()).toEqual([]);
  });

  test("should_keep_the_heading_style_when_enter_splits_off_a_paragraph_at_its_end", () => {
    const plugin = HeadingLookExtension.config.addProseMirrorPlugins!.call({} as never)[0]!;
    const doc = PmNode.fromJSON(schema, {
      type: "doc",
      content: [
        { type: "heading", attrs: { level: 2 }, content: [{ type: "text", text: "Hello" }] },
        { type: "paragraph", content: [{ type: "text", text: "Body" }] },
      ],
    });
    const style = { family: "Times", size: 10, weight: 400, italic: true, color: null };
    let state = EditorState.create({ doc, plugins: [plugin] });
    state = state.apply(state.tr.setMeta(plugin, { headings: [{ path: [0], text: "A. Hello", style }], bodySize: 10 }));
    const styled = () =>
      (plugin.props.decorations!.call(plugin, state) as DecorationSet)
        .find()
        .filter((d) => (d as unknown as { type: { attrs?: { style?: string } } }).type.attrs?.style)
        .map((d) => [d.from, d.to]);
    expect(styled()).toEqual([[0, 7]]);
    // Enter at the end of the heading: the new paragraph goes right at its edge.
    state = state.apply(state.tr.setSelection(TextSelection.create(state.doc, 6)));
    splitBlock(state, (tr) => (state = state.apply(tr)));
    expect(state.doc.child(1).type.name).toBe("paragraph");
    expect(styled()).toEqual([[0, 7]]);
    // Typing before the heading moves its style along.
    state = state.apply(state.tr.insert(0, schema.nodes.paragraph!.create(null, schema.text("x"))));
    expect(styled()).toEqual([[3, 10]]);
  });

  test("should_take_the_number_before_the_heading_text", () => {
    expect([headingNumber("2.1 Background", "Background"), headingNumber("Chapter 3: Results", "Results"), headingNumber("Intro", "Intro")]).toEqual([
      "2.1",
      "Chapter 3:",
      "",
    ]);
  });

  test("should_only_show_real_colours", () => {
    expect([isTintedColor("#000000"), isTintedColor("#333333"), isTintedColor("#00a0e1"), isTintedColor(null)]).toEqual([
      false,
      false,
      true,
      false,
    ]);
  });

  test("should_size_headings_relative_to_the_body", () => {
    const style = headingStyle({ family: "Aptos", size: 16, weight: 700, italic: false, color: "#000000" }, 11);
    expect(style).toBe('font-family: "Aptos", var(--doc-heading-font, inherit); font-size: 1.455em; font-weight: 700; font-style: normal');
  });
});
