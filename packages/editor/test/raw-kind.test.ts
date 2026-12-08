/** How raw Typst blocks that draw nothing display: comments and imports. */
import { describe, expect, test } from "bun:test";
import { rawDisplay } from "../src/raw-kind";

describe("rawDisplay", () => {
  test("should_show_line_comments_without_their_markers_as_a_note", () => {
    expect(rawDisplay("// Example usage of the template\n// Compile with: typst compile main.typ")).toEqual({
      kind: "note",
      text: "Example usage of the template\nCompile with: typst compile main.typ",
    });
  });

  test("should_drop_decorative_rule_lines", () => {
    const banner = "// ═══════════════\n// CHAPTER 2: THEORETICAL FRAMEWORK\n// ═══════════════";
    expect(rawDisplay(banner)).toEqual({ kind: "comment", text: "CHAPTER 2: THEORETICAL FRAMEWORK" });
  });

  test("should_read_a_block_comment", () => {
    expect(rawDisplay("/* A note\n * on two lines */")).toEqual({ kind: "note", text: "A note\non two lines" });
  });

  test("should_describe_imports_by_package_name", () => {
    expect(rawDisplay('#import "@mycel/sdk:0.1.0": request, when-ready')).toEqual({
      kind: "import",
      text: "Uses request, when-ready from @mycel/sdk 0.1.0",
    });
  });

  test("should_describe_several_imports_and_wildcards", () => {
    expect(rawDisplay('#import "@preview/cetz:0.4.0": *\n#import "chapters/util.typ" as util')).toEqual({
      kind: "import",
      text: "Uses everything from cetz 0.4.0; chapters/util.typ as util",
    });
  });

  test("should_leave_code_alone", () => {
    for (const source of ["#set text(size: 12pt)", "// note\n#let x = 1", "#import \"a.typ\": x\n#show: x"]) {
      expect(rawDisplay(source)).toBeUndefined();
    }
  });
});
