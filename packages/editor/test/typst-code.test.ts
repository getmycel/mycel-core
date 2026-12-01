/** Typed Typst code: which paragraphs convert, and how (the plugin itself is covered by the web smoke test). */
import { describe, expect, test } from "bun:test";
import { getSchema, type JSONContent } from "@tiptap/core";
import { Node as PmNode } from "@tiptap/pm/model";
import { EditorState } from "@tiptap/pm/state";
import { mycelExtensions } from "../src/schema";
import { codeCandidate, codeConversion, typedCall } from "../src/typst-code";

const schema = getSchema(mycelExtensions());
const text = (t: string, marks?: JSONContent["marks"]): JSONContent => ({ type: "text", text: t, ...(marks ? { marks } : {}) });
const para = (...content: JSONContent[]): JSONContent => ({ type: "paragraph", content });
const docOf = (...content: JSONContent[]) => PmNode.fromJSON(schema, { type: "doc", content });

describe("typedCall", () => {
  test("should_accept_complete_calls", () => {
    for (const t of ["#line()", '#image("a.png")', "#align(center)[hi]", "#box[x]", "see #emph[x] now", "#calc.max(1, 2)", "#text(fill: red)[a (b) c]"]) {
      expect(typedCall(t)).toBe(true);
    }
  });

  test("should_wait_for_unclosed_brackets_and_strings", () => {
    for (const t of ["#line(", '#image("a.png)', '#image("a.png"', "#align(center)[hi", "#f(a, [b)"]) {
      expect(typedCall(t)).toBe(false);
    }
  });

  test("should_leave_prose_and_hashtags_alone", () => {
    for (const t of ["#hashtag", "issue #12 (fixed)", "plain text", "\\#line()", "a#line()"]) {
      expect(typedCall(t)).toBe(false);
    }
  });

  test("should_treat_quotes_in_content_and_parens_in_strings_as_text", () => {
    expect(typedCall('#quote[He said "hi]')).toBe(true);
    expect(typedCall('#text(")")[x]')).toBe(true);
  });
});

describe("codeCandidate", () => {
  test("should_offer_a_plain_paragraph_with_a_call", () => {
    expect(codeCandidate(docOf(para(text("#line()"))), 0)).toBe("#line()");
  });

  test("should_skip_code_marks_and_non_paragraphs", () => {
    const code = { type: "code" };
    expect(codeCandidate(docOf(para(text("#line()", [code]))), 0)).toBeUndefined();
    expect(codeCandidate(docOf({ type: "heading", attrs: { level: 1 }, content: [text("#line()")] }), 0)).toBeUndefined();
  });
});

describe("codeConversion", () => {
  const line = { type: "doc", content: [{ type: "functionBlock", attrs: { name: "line", args: [], hasBody: false } }] };

  test("should_replace_the_paragraph_with_the_imported_blocks", () => {
    const state = EditorState.create({ doc: docOf(para(text("#line()")), para(text("next"))) });
    const tr = codeConversion(state, 0, "#line()", line);
    expect(tr?.doc.firstChild?.type.name).toBe("functionBlock");
    expect(tr?.doc.lastChild?.textContent).toBe("next");
  });

  test("should_do_nothing_when_the_text_changed_meanwhile", () => {
    const state = EditorState.create({ doc: docOf(para(text("#line() and more"))) });
    expect(codeConversion(state, 0, "#line()", line)).toBeNull();
  });

  test("should_do_nothing_when_the_import_is_the_same_paragraph", () => {
    const state = EditorState.create({ doc: docOf(para(text("#x()"))) });
    expect(codeConversion(state, 0, "#x()", { type: "doc", content: [para(text("#x()"))] })).toBeNull();
  });

  test("should_refuse_blocks_where_the_schema_wants_a_paragraph", () => {
    const list = { type: "bulletList", content: [{ type: "listItem", content: [para(text("#line()"))] }] };
    const state = EditorState.create({ doc: docOf(list) });
    // Position 2: inside bulletList (1) and listItem (2), before the paragraph.
    expect(codeConversion(state, 2, "#line()", line)).toBeNull();
  });

  test("should_allow_an_inline_result_inside_a_list_item", () => {
    const list = { type: "bulletList", content: [{ type: "listItem", content: [para(text("#line(length: 1em) x"))] }] };
    const state = EditorState.create({ doc: docOf(list) });
    const inline = { type: "doc", content: [para({ type: "rawInline", attrs: { source: "#line(length: 1em)" } }, text(" x"))] };
    const tr = codeConversion(state, 2, "#line(length: 1em) x", inline);
    expect(tr?.doc.firstChild?.firstChild?.firstChild?.firstChild?.type.name).toBe("rawInline");
  });
});
