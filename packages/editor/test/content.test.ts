/** Content blocks as plain markup (template option fields). */
import { describe, expect, test } from "bun:test";
import { documentTitle, unwrapContent, wrapContent } from "../src/content";

describe("unwrapContent", () => {
  test("should_return_markup_inside_a_single_content_block", () => {
    expect(unwrapContent("[My *title*]")).toBe("My *title*");
    expect(unwrapContent(" [a [nested] b] ")).toBe("a [nested] b");
  });

  test("should_reject_other_code", () => {
    expect(unwrapContent("none")).toBeUndefined();
    expect(unwrapContent('"en"')).toBeUndefined();
    expect(unwrapContent("[a] + [b]")).toBeUndefined();
  });

  test("should_skip_escaped_brackets", () => {
    expect(unwrapContent("[a \\] b]")).toBe("a \\] b");
  });
});

describe("wrapContent", () => {
  test("should_wrap_markup_in_brackets", () => {
    expect(wrapContent("My *title*")).toBe("[My *title*]");
  });

  test("should_keep_balanced_brackets", () => {
    expect(wrapContent("a [b] c")).toBe("[a [b] c]");
  });

  test("should_escape_brackets_that_do_not_pair", () => {
    expect(wrapContent("a ] b [ c")).toBe("[a \\] b \\[ c]");
  });

  test("should_not_let_a_trailing_backslash_escape_the_closing_bracket", () => {
    expect(wrapContent("path\\")).toBe("[path\\\\]");
    expect(wrapContent("a\\\\\\")).toBe("[a\\\\\\\\]");
    expect(wrapContent("a\\\\")).toBe("[a\\\\]");
  });

  test("should_round_trip_with_unwrap", () => {
    for (const markup of ["", "plain", "a [b] *c*", "x \\] y"]) {
      expect(unwrapContent(wrapContent(markup))).toBe(markup);
    }
  });
});

describe("documentTitle", () => {
  const withTitle = (value: string) => ({ document: { args: [{ name: "author", value: '"T"' }, { name: "title", value }], at: 0 } });

  test("should_read_a_content_block_or_a_plain_string", () => {
    expect(documentTitle(withTitle("[A *bold* paper]"))).toBe("A bold paper");
    expect(documentTitle(withTitle('"Notes"'))).toBe("Notes");
  });

  test("should_give_nothing_for_other_code_or_no_metadata", () => {
    expect(documentTitle(withTitle("title"))).toBeUndefined();
    expect(documentTitle(withTitle("[ ]"))).toBeUndefined();
    expect(documentTitle({ package: "@preview/x:1.0.0" })).toBeUndefined();
    expect(documentTitle(null)).toBeUndefined();
  });
});
