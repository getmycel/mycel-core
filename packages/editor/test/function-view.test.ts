/** Header text of function blocks. */
import { describe, expect, test } from "bun:test";
import { formatCall } from "../src/function-view";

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
