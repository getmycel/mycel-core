/** Editing polish: block diagnostics, link helpers and the Typst paste heuristic. */
import { describe, expect, test } from "bun:test";
import { getSchema } from "@tiptap/core";
import { Node as PmNode } from "@tiptap/pm/model";
import { EditorState, TextSelection } from "@tiptap/pm/state";
import { diagnosticDecorations } from "../src/diagnostics";
import { linkRange, normalizeHref } from "../src/format";
import { mycelExtensions } from "../src/schema";
import { looksLikeTypst } from "../src/typst-paste";

const schema = getSchema(mycelExtensions());
const text = (t: string, marks?: unknown[]) => ({ type: "text", text: t, ...(marks ? { marks } : {}) });
const para = (...content: unknown[]) => ({ type: "paragraph", content });

describe("diagnosticDecorations", () => {
  const doc = PmNode.fromJSON(schema, { type: "doc", content: [para(text("ab")), para(text("cd"))] });

  test("should_mark_the_block_and_add_one_message_after_it", () => {
    const set = diagnosticDecorations(doc, [
      { path: [1], severity: "error", message: "unknown variable" },
      { path: [1], severity: "warning", message: "unused" },
    ]);
    const found = set.find();
    const node = found.find((d) => d.from === 4 && d.to === 8);
    expect(node).toBeDefined();
    expect((node as unknown as { type: { attrs: { class: string } } }).type.attrs.class).toContain("mycel-diagnostic-error");
    expect(found.filter((d) => d.from === d.to && d.from === 8)).toHaveLength(1);
  });

  test("should_skip_paths_that_no_longer_exist", () => {
    expect(diagnosticDecorations(doc, [{ path: [5], severity: "error", message: "x" }]).find()).toHaveLength(0);
  });
});

describe("normalizeHref", () => {
  test("should_add_https_to_a_bare_domain", () => {
    expect(normalizeHref(" example.com/a ")).toBe("https://example.com/a");
  });

  test("should_keep_schemes_anchors_and_paths", () => {
    expect(normalizeHref("http://x.org")).toBe("http://x.org");
    expect(normalizeHref("#intro")).toBe("#intro");
    expect(normalizeHref("/docs")).toBe("/docs");
  });

  test("should_turn_an_email_address_into_mailto", () => {
    expect(normalizeHref("me@example.com")).toBe("mailto:me@example.com");
  });

  test("should_be_empty_for_blank_input", () => {
    expect(normalizeHref("  ")).toBe("");
  });
});

describe("linkRange", () => {
  const link = { type: "link", attrs: { href: "https://typst.app" } };
  const doc = PmNode.fromJSON(schema, { type: "doc", content: [para(text("see "), text("Typst", [link]), text(" now"))] });

  test("should_cover_the_whole_link_at_the_caret", () => {
    const state = EditorState.create({ doc, selection: TextSelection.create(doc, 7) });
    expect(linkRange(state)).toEqual({ from: 5, to: 10 });
  });

  test("should_be_undefined_at_a_caret_outside_links", () => {
    const state = EditorState.create({ doc, selection: TextSelection.create(doc, 2) });
    expect(linkRange(state)).toBeUndefined();
  });

  test("should_be_the_selection_when_text_is_selected", () => {
    const state = EditorState.create({ doc, selection: TextSelection.create(doc, 1, 4) });
    expect(linkRange(state)).toEqual({ from: 1, to: 4 });
  });
});

describe("looksLikeTypst", () => {
  test.each([
    "= Introduction\nSome text.",
    "- one\n- two",
    "+ first",
    "#figure(image(\"a.png\"), caption: [A])",
    "Some *bold* text.",
    "Area is $pi r^2$.",
    "$ sum_(i=1)^n i $",
    "```rust\nfn main() {}\n```",
    "See the intro <intro>\nmore",
    "Call #lorem(5) here",
  ])("should_be_true_for_markup_%#", (source) => {
    expect(looksLikeTypst(source)).toBe(true);
  });

  test.each([
    "Just a plain sentence.",
    "Two paragraphs\n\nof plain prose.",
    "Costs $5 or $10 today",
    "a * b * c",
    "email me at a@b.com",
    "issue #42 is fixed",
  ])("should_be_false_for_prose_%#", (source) => {
    expect(looksLikeTypst(source)).toBe(false);
  });
});

describe("strikethrough shortcut", () => {
  test("should_use_mod_shift_x_and_leave_mod_shift_s_to_save_as", () => {
    const strikes = mycelExtensions().filter((extension) => extension.name === "strike");
    expect(strikes).toHaveLength(1);
    // Only the keys matter; the commands aren't run, so a bare `this` does.
    const add = strikes[0]!.config.addKeyboardShortcuts as ((this: unknown) => Record<string, unknown>) | undefined;
    const shortcuts = add?.call({ editor: {} }) ?? {};
    expect(Object.keys(shortcuts)).toEqual(["Mod-Shift-x"]);
  });
});
