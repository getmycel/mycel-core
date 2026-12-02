/** Header text of function blocks. */
import { describe, expect, test } from "bun:test";
import { callSource, formatCall } from "../src/function-view";

describe("function call header", () => {
  test("should_format_named_and_positional_args_like_typst", () => {
    expect(formatCall("figure", [{ name: null, value: "image(\"a.png\")" }, { name: "caption", value: "[A]" }])).toBe(
      '#figure(image("a.png"), caption: [A])',
    );
  });

  test("should_omit_parentheses_when_there_are_no_args", () => {
    expect(formatCall("slide", [])).toBe("#slide");
  });

  test("should_show_placeholder_when_name_is_empty", () => {
    expect(formatCall("", [])).toBe("#…");
  });
});

describe("call source for editing", () => {
  test("should_keep_a_short_call_on_one_line", () => {
    expect(callSource("v", [{ name: null, value: "1em" }])).toBe("#v(1em)");
  });

  test("should_put_each_argument_of_a_long_call_on_its_own_line", () => {
    const source = callSource("figure", [
      { name: null, value: "table(columns: (1fr, 2fr), [Category], [Description])" },
      { name: "caption", value: "[Barriers to digital transformation in interviewed SMEs]" },
    ]);
    expect(source).toBe(
      "#figure(\n  table(columns: (1fr, 2fr), [Category], [Description]),\n  caption: [Barriers to digital transformation in interviewed SMEs],\n)",
    );
  });

  test("should_indent_the_lines_of_a_multi_line_argument", () => {
    expect(callSource("when-ready", [{ name: null, value: "res => box(\n  inset: 8pt,\n)" }])).toBe(
      "#when-ready(\n  res => box(\n    inset: 8pt,\n  ),\n)",
    );
  });
});
