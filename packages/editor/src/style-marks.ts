/**
 * Typst's styling calls as marks, mirroring `crates/doc-model` (`mark::COLOR`
 * and friends): `#text(purple)[..]` is purple text in the editor and stays
 * editable, and so are `#highlight`, `#smallcaps`, `#sub` and `#super`.
 *
 * `InlineCalls` turns a call typed into a paragraph into what it is: one of
 * these marks when it is a styling call, otherwise an inline Typst atom
 * (`rawInline`) that compiles, instead of escaped text.
 */
import { Extension, InputRule, Mark, mergeAttributes } from "@tiptap/core";
import type { Mark as PmMark, MarkType, Node as PmNode, Schema } from "@tiptap/pm/model";

/** Typst's named colours (`std.color`), as CSS. */
const NAMED: Record<string, string> = {
  black: "#000000",
  gray: "#aaaaaa",
  silver: "#dddddd",
  white: "#ffffff",
  navy: "#001f3f",
  blue: "#0074d9",
  aqua: "#7fdbff",
  teal: "#39cccc",
  eastern: "#239dad",
  purple: "#b10dc9",
  fuchsia: "#f012be",
  maroon: "#85144b",
  red: "#ff4136",
  orange: "#ff851b",
  yellow: "#ffdc00",
  olive: "#3d9970",
  green: "#2ecc40",
  lime: "#01ff70",
};

/** Named colours in the order the colour menu offers them. */
export const TYPST_COLORS = Object.keys(NAMED);

/** Typst's default highlight fill (`#fffd11a1`). */
const DEFAULT_HIGHLIGHT = "rgba(255, 253, 17, 0.63)";

/** A Typst number or percentage (`128`, `50%`) as 0–255, or as 0–1 with `unit`. */
function channel(value: string, unit = false): number | undefined {
  const text = value.trim();
  const percent = /^(-?[\d.]+)%$/.exec(text);
  if (percent) return (Number(percent[1]) / 100) * (unit ? 1 : 255);
  const number = Number(text);
  return Number.isFinite(number) ? number : undefined;
}

/**
 * A Typst colour expression as CSS: named colours, `rgb("#hex")`,
 * `rgb(r, g, b)`, `luma(..)`; a method on one (`purple.lighten(20%)`) shows
 * its base colour. `undefined` for anything else (shown in the text colour).
 */
export function typstColorCss(code: string): string | undefined {
  const text = code.trim();
  const named = /^([a-z]+)(?:\.[\w-]+\(.*\))*$/.exec(text);
  if (named) return NAMED[named[1]!];
  const hex = /^rgb\(\s*"(#?[0-9a-fA-F]{3,8})"\s*\)$/.exec(text);
  if (hex) return hex[1]!.startsWith("#") ? hex[1] : `#${hex[1]}`;
  const rgb = /^rgb\(([^()]*)\)$/.exec(text);
  if (rgb) {
    const parts = rgb[1]!.split(",").map((part) => channel(part));
    if (parts.length >= 3 && parts.every((part) => part !== undefined)) {
      const [r, g, b, a] = parts as number[];
      return a === undefined ? `rgb(${r} ${g} ${b})` : `rgb(${r} ${g} ${b} / ${a / 255})`;
    }
  }
  const luma = /^luma\(([^(),]*)\)$/.exec(text);
  if (luma) {
    const value = channel(luma[1]!);
    if (value !== undefined) return `rgb(${value} ${value} ${value})`;
  }
  return undefined;
}

/** Whether Typst code is a colour, as the importer decides (`is_color` in `crates/doc-model`). */
export function isTypstColor(code: string): boolean {
  const text = code.trim();
  return (
    /^[a-z]+$/.test(text) ? text in NAMED : /^(?:rgb|luma|cmyk|oklab|oklch|color\.[\w-]+)\(.*\)$/s.test(text) ||
      /^[a-z]+\.[\w-]+\(.*\)$/s.test(text) && text.split(".")[0]! in NAMED
  );
}

/** `#text(<color>)[..]`; attribute `color` is Typst code (`purple`, `rgb("#1e88e5")`). */
export const TypstColor = Mark.create({
  name: "color",
  addAttributes() {
    return { color: { default: null } };
  },
  parseHTML() {
    return [{ tag: "span[data-color]", getAttrs: (el) => ({ color: (el as HTMLElement).dataset.color }) }];
  },
  renderHTML({ mark, HTMLAttributes }) {
    const color = String(mark.attrs.color ?? "");
    const css = typstColorCss(color);
    return ["span", mergeAttributes(HTMLAttributes, { "data-color": color, style: css ? `color: ${css}` : null }), 0];
  },
});

/** `#highlight[..]`; optional attribute `fill` (Typst code). */
export const TypstHighlight = Mark.create({
  name: "highlight",
  addAttributes() {
    return { fill: { default: null } };
  },
  parseHTML() {
    return [{ tag: "mark", getAttrs: (el) => ({ fill: (el as HTMLElement).dataset.fill ?? null }) }];
  },
  renderHTML({ mark, HTMLAttributes }) {
    const fill = mark.attrs.fill as string | null;
    const css = fill ? typstColorCss(fill) : DEFAULT_HIGHLIGHT;
    return [
      "mark",
      mergeAttributes(HTMLAttributes, { "data-fill": fill ?? null, style: `background: ${css ?? DEFAULT_HIGHLIGHT}; color: inherit` }),
      0,
    ];
  },
});

/** `#smallcaps[..]`. */
export const TypstSmallcaps = Mark.create({
  name: "smallcaps",
  parseHTML() {
    return [{ tag: "span[data-smallcaps]" }];
  },
  renderHTML({ HTMLAttributes }) {
    return ["span", mergeAttributes(HTMLAttributes, { "data-smallcaps": "", style: "font-variant: small-caps" }), 0];
  },
});

/** Subscript, `#sub[..]`. */
export const TypstSub = Mark.create({
  name: "sub",
  excludes: "super",
  parseHTML() {
    return [{ tag: "sub" }];
  },
  renderHTML({ HTMLAttributes }) {
    return ["sub", HTMLAttributes, 0];
  },
});

/** Superscript, `#super[..]`. */
export const TypstSuper = Mark.create({
  name: "super",
  excludes: "sub",
  parseHTML() {
    return [{ tag: "sup" }];
  },
  renderHTML({ HTMLAttributes }) {
    return ["sup", HTMLAttributes, 0];
  },
});

/** A call's name: an identifier, optionally with field access (`emoji.face`). */
const NAME = String.raw`[a-zA-Z][\w-]*(?:\.[a-zA-Z][\w-]*)*`;
/** Arguments in parentheses, one level of nesting (`(fill: rgb("#f00"))`). */
const ARGS = String.raw`\((?:[^()]|\([^()]*\))*\)`;
/** A call with a body, completed by typing its closing `]` (not after a backslash). */
export const INLINE_CALL_INPUT = new RegExp(String.raw`(?<!\\)#(${NAME})(${ARGS})?\[([^\[\]]*)\]$`);
/** A call without a body, completed by a space (not Enter: a call alone on a line becomes a block): needs arguments or a field access, so `#tag ` stays text. */
export const INLINE_CALL_SPACE_INPUT = new RegExp(String.raw`(?<!\\)#((?:${NAME}${ARGS})|(?:[a-zA-Z][\w-]*(?:\.[a-zA-Z][\w-]*)+)) $`);

/** The mark a styling call stands for (`text(purple)` → colour), or `undefined`. */
export function styleMarkOf(schema: Schema, name: string, args: string | undefined): PmMark | undefined {
  const inner = args?.slice(1, -1).trim() ?? "";
  const type = (n: string): MarkType | undefined => schema.marks[n];
  const plain = (n: string) => (inner === "" ? type(n)?.create() : undefined);
  switch (name) {
    case "strong":
      return plain("bold");
    case "emph":
      return plain("italic");
    case "underline":
    case "strike":
    case "smallcaps":
    case "sub":
    case "super":
      return plain(name);
    case "highlight": {
      if (inner === "") return type("highlight")?.create();
      const fill = /^fill\s*:\s*(.+)$/s.exec(inner)?.[1]?.trim();
      return fill && isTypstColor(fill) ? type("highlight")?.create({ fill }) : undefined;
    }
    case "text": {
      const color = inner.replace(/^fill\s*:\s*/, "").trim();
      return color && !color.includes(",") && isTypstColor(color) ? type("color")?.create({ color }) : undefined;
    }
    default:
      return undefined;
  }
}

/** Typed `#name(..)[..]` becomes a styled run or a `rawInline`; `#name(..) ` / `#a.b ` a `rawInline`. */
export const InlineCalls = Extension.create({
  name: "inlineCalls",
  addInputRules() {
    const raw = (schema: Schema, source: string, marks: readonly PmMark[]): PmNode | undefined =>
      schema.nodes.rawInline?.create({ source }, undefined, marks);
    /** The call is all its paragraph holds: it becomes a block when the caret leaves the line. */
    const wholeParagraph = (doc: PmNode, from: number, to: number) => {
      const $from = doc.resolve(from);
      return $from.parent.type.name === "paragraph" && $from.parentOffset === 0 && to === $from.end();
    };
    return [
      new InputRule({
        find: INLINE_CALL_INPUT,
        handler: ({ state, range, match }) => {
          const [source, name, args, body] = match as unknown as [string, string, string | undefined, string];
          const marks = state.doc.resolve(range.from).marks();
          const style = styleMarkOf(state.schema, name, args);
          if (!style && wholeParagraph(state.doc, range.from, range.to)) return null;
          const node = style && body
            ? state.schema.text(body, style.addToSet(marks))
            : raw(state.schema, source, marks);
          if (!node) return null;
          state.tr.replaceWith(range.from, range.to, node);
          // The styled text continues unstyled after the call, like in Typst.
          if (style) state.tr.removeStoredMark(style.type);
        },
      }),
      new InputRule({
        find: INLINE_CALL_SPACE_INPUT,
        handler: ({ state, range, match }) => {
          const source = `#${match[1]}`;
          if (wholeParagraph(state.doc, range.from, range.to)) return null;
          const marks = state.doc.resolve(range.from).marks();
          const node = raw(state.schema, source, marks);
          if (!node) return null;
          state.tr.replaceWith(range.from, range.to, [node, state.schema.text(" ", marks)]);
        },
      }),
    ];
  },
});
