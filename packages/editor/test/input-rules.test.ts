/** Input-rule patterns (no DOM needed: these test the regular expressions only). */
import { describe, expect, test } from "bun:test";
import { MATH_INLINE_INPUT } from "../src/schema";

describe("inline math input rule", () => {
  test("should_capture_source_when_closing_dollar_is_typed", () => {
    expect("see $a^2 + b^2$".match(MATH_INLINE_INPUT)?.[2]).toBe("a^2 + b^2");
    expect("$x$".match(MATH_INLINE_INPUT)?.[1]).toBe("$x$");
  });

  test("should_not_match_when_math_is_padded_like_display_math", () => {
    expect("$ x $".match(MATH_INLINE_INPUT)).toBeNull();
    expect("$x $".match(MATH_INLINE_INPUT)).toBeNull();
  });

  test("should_not_match_when_dollar_is_escaped_or_doubled", () => {
    expect("price \\$5 and $".match(MATH_INLINE_INPUT)).toBeNull();
    expect("$$".match(MATH_INLINE_INPUT)).toBeNull();
    expect("$$x$".match(MATH_INLINE_INPUT)).toBeNull();
  });
});
