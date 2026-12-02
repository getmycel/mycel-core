/** Style marks (colour, highlight, small caps, sub/superscript) and typed inline calls. */
import { describe, expect, test } from "bun:test";
import { getSchema } from "@tiptap/core";
import {
  INLINE_CALL_INPUT,
  INLINE_CALL_SPACE_INPUT,
  isTypstColor,
  mycelExtensions,
  styleMarkOf,
  typstColorCss,
} from "../src/index";

const schema = getSchema(mycelExtensions());

describe("typed inline calls", () => {
  test("should_match_a_call_with_a_body_when_its_bracket_closes", () => {
    const match = "Observability #text(purple)[hello]".match(INLINE_CALL_INPUT);
    expect(match?.[0]).toBe("#text(purple)[hello]");
    expect([match?.[1], match?.[2], match?.[3]]).toEqual(["text", "(purple)", "hello"]);
  });

  test("should_match_nested_parentheses_in_arguments", () => {
    expect('#text(fill: rgb("#ff0000"))[x]'.match(INLINE_CALL_INPUT)?.[2]).toBe('(fill: rgb("#ff0000"))');
  });

  test("should_not_match_an_escaped_hash", () => {
    expect("\\#text(purple)[hello]".match(INLINE_CALL_INPUT)).toBeNull();
  });

  test("should_match_a_call_without_a_body_on_space_only_with_arguments_or_a_field", () => {
    expect("see #emoji.face ".match(INLINE_CALL_SPACE_INPUT)?.[1]).toBe("emoji.face");
    expect("#lorem(20) ".match(INLINE_CALL_SPACE_INPUT)?.[1]).toBe("lorem(20)");
    expect("a #hashtag ".match(INLINE_CALL_SPACE_INPUT)).toBeNull();
  });
});

describe("style marks", () => {
  test("should_map_a_coloured_text_call_to_a_colour_mark", () => {
    const mark = styleMarkOf(schema, "text", "(purple)");
    expect(mark?.type.name).toBe("color");
    expect(mark?.attrs.color).toBe("purple");
    expect(styleMarkOf(schema, "text", '(fill: rgb("#1e88e5"))')?.attrs.color).toBe('rgb("#1e88e5")');
  });

  test("should_not_map_text_calls_with_other_arguments", () => {
    expect(styleMarkOf(schema, "text", "(12pt)")).toBeUndefined();
    expect(styleMarkOf(schema, "text", "(red, size: 12pt)")).toBeUndefined();
  });

  test("should_map_plain_styling_calls", () => {
    for (const [name, mark] of [["strong", "bold"], ["emph", "italic"], ["smallcaps", "smallcaps"], ["sub", "sub"], ["super", "super"], ["highlight", "highlight"]]) {
      expect(styleMarkOf(schema, name!, undefined)?.type.name).toBe(mark!);
    }
    expect(styleMarkOf(schema, "highlight", "(fill: aqua)")?.attrs.fill).toBe("aqua");
    expect(styleMarkOf(schema, "figure", undefined)).toBeUndefined();
  });

  test("should_read_typst_colours_as_css", () => {
    expect(typstColorCss("purple")).toBe("#b10dc9");
    expect(typstColorCss("purple.lighten(20%)")).toBe("#b10dc9");
    expect(typstColorCss('rgb("#1e88e5")')).toBe("#1e88e5");
    expect(typstColorCss("rgb(255, 0, 0)")).toBe("rgb(255 0 0)");
    expect(typstColorCss("luma(50%)")).toBe("rgb(127.5 127.5 127.5)");
    expect(typstColorCss("12pt")).toBeUndefined();
  });

  test("should_tell_colours_from_other_values_like_the_importer", () => {
    expect(isTypstColor("purple")).toBe(true);
    expect(isTypstColor('rgb("#fff")')).toBe(true);
    expect(isTypstColor("red.darken(10%)")).toBe(true);
    expect(isTypstColor("12pt")).toBe(false);
    expect(isTypstColor("hello")).toBe(false);
  });
});
