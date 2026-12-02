/**
 * Headings that look like the template's: after each compile the host
 * reports how Typst set every heading (its number, font, size, weight, style
 * and colour), and the editor shows the same, so a thesis template's
 * "2.1 Background" in its heading font appears as such while writing.
 *
 * The number is a widget before the heading's text (not part of it: Typst
 * adds it); the look is a node decoration's inline style. Sizes are relative
 * to the body text, so they follow the editor's own text size.
 */
import { type Editor, Extension } from "@tiptap/core";
import type { Node as PmNode } from "@tiptap/pm/model";
import { Plugin, PluginKey } from "@tiptap/pm/state";
import { Decoration, DecorationSet } from "@tiptap/pm/view";
import { posAtPath } from "./reveal";

/** How the template set a heading (from `@mycel/engine`'s `RangeText`). */
export interface HeadingLook {
  path: readonly number[];
  /** The heading as printed, number included, e.g. `2.1 Background`. */
  text: string;
  /**
   * The heading's own text in the compiled document. The number is `text`
   * minus this, so it stays while the user types ahead of the compile
   * (comparing with the editor's current text would drop it until the next
   * compile catches up). Without it, the editor's text is used.
   */
  own?: string;
  style: {
    family: string;
    size: number;
    weight: number;
    italic: boolean;
    color: string | null;
  } | null;
}

/** The heading looks and the body size (points) they are relative to. */
export interface HeadingLooks {
  headings: readonly HeadingLook[];
  bodySize: number | null;
}

const lookKey = new PluginKey<DecorationSet>("mycelHeadingLook");

/** The part of `printed` before the heading's own text, e.g. `2.1` or `Chapter 3:`. */
export function headingNumber(printed: string, text: string): string {
  const shown = printed.trim();
  const own = text.trim().replace(/\s+/g, " ");
  if (!own || !shown.endsWith(own)) return "";
  return shown.slice(0, shown.length - own.length).trim();
}

/** A colour worth showing in both themes: not a near-black or near-white grey. */
export function isTintedColor(hex: string | null): boolean {
  const match = hex && /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})/i.exec(hex);
  if (!match) return false;
  const [r, g, b] = match.slice(1, 4).map((h) => parseInt(h, 16) / 255);
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const saturation = max === 0 ? 0 : (max - min) / max;
  return saturation > 0.25 && max > 0.2;
}

/** The inline style for a heading set like `style`, relative to `bodySize`. */
export function headingStyle(style: NonNullable<HeadingLook["style"]>, bodySize: number | null): string {
  const rules = [`font-family: "${style.family.replace(/"/g, "")}", var(--doc-heading-font, inherit)`];
  if (bodySize && bodySize > 0) rules.push(`font-size: ${(style.size / bodySize).toFixed(3)}em`);
  rules.push(`font-weight: ${style.weight}`, `font-style: ${style.italic ? "italic" : "normal"}`);
  if (isTintedColor(style.color)) rules.push(`color: ${style.color}`);
  return rules.join("; ");
}

function numberWidget(number: string): () => HTMLElement {
  return () => {
    const span = document.createElement("span");
    span.className = "heading-number";
    span.contentEditable = "false";
    span.textContent = number;
    return span;
  };
}

/** The decorations for `looks` on `doc`; stale paths and non-headings are skipped. */
export function headingLookDecorations(doc: PmNode, looks: HeadingLooks): DecorationSet {
  const decorations: Decoration[] = [];
  for (const look of looks.headings) {
    const pos = posAtPath(doc, look.path);
    const node = pos === undefined ? null : doc.nodeAt(pos);
    if (pos === undefined || node?.type.name !== "heading") continue;
    if (look.style) decorations.push(Decoration.node(pos, pos + node.nodeSize, { style: headingStyle(look.style, looks.bodySize) }));
    const number = headingNumber(look.text, look.own ?? node.textContent);
    if (number) {
      decorations.push(
        Decoration.widget(pos + 1, numberWidget(number), { side: -1, ignoreSelection: true, key: `heading-number-${number}` }),
      );
    }
  }
  return DecorationSet.create(doc, decorations);
}

/** Replace the heading looks (after a compile; empty headings clear them). */
export function setHeadingLooks(editor: Editor, looks: HeadingLooks): void {
  if (editor.isDestroyed) return;
  editor.view.dispatch(editor.state.tr.setMeta(lookKey, looks).setMeta("addToHistory", false));
}

/** Shows the heading looks set with `setHeadingLooks`; edits move them along until the next compile. */
export const HeadingLookExtension = Extension.create({
  name: "mycelHeadingLook",
  addProseMirrorPlugins() {
    return [
      new Plugin<DecorationSet>({
        key: lookKey,
        state: {
          init: () => DecorationSet.empty,
          apply(tr, set) {
            const next = tr.getMeta(lookKey) as HeadingLooks | undefined;
            if (next) return headingLookDecorations(tr.doc, next);
            return tr.docChanged ? set.map(tr.mapping, tr.doc) : set;
          },
        },
        props: {
          decorations: (state) => lookKey.getState(state),
        },
      }),
    ];
  },
});
