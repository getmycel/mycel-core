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
import { Plugin, PluginKey, type Transaction } from "@tiptap/pm/state";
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

const lookKey = new PluginKey<LookState>("mycelHeadingLook");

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

/** A heading look at the position of its heading in the current document. */
interface PlacedLook {
  pos: number;
  look: HeadingLook;
}

/** The plugin state: where each look is, and the decorations drawn from that. */
interface LookState {
  placed: readonly PlacedLook[];
  bodySize: number | null;
  set: DecorationSet;
}

const EMPTY: LookState = { placed: [], bodySize: null, set: DecorationSet.empty };

function place(doc: PmNode, looks: HeadingLooks): PlacedLook[] {
  return looks.headings.flatMap((look) => {
    const pos = posAtPath(doc, look.path);
    return pos === undefined ? [] : [{ pos, look }];
  });
}

/** The decorations for looks placed on `doc`; positions that aren't headings are skipped. */
function decorate(doc: PmNode, placed: readonly PlacedLook[], bodySize: number | null): DecorationSet {
  const decorations: Decoration[] = [];
  for (const { pos, look } of placed) {
    const node = doc.nodeAt(pos);
    if (node?.type.name !== "heading") continue;
    if (look.style) decorations.push(Decoration.node(pos, pos + node.nodeSize, { style: headingStyle(look.style, bodySize) }));
    const number = headingNumber(look.text, look.own ?? node.textContent);
    if (number) {
      decorations.push(
        Decoration.widget(pos + 1, numberWidget(number), { side: -1, ignoreSelection: true, key: `heading-number-${number}` }),
      );
    }
  }
  return DecorationSet.create(doc, decorations);
}

/** The decorations for `looks` on `doc`; stale paths and non-headings are skipped. */
export function headingLookDecorations(doc: PmNode, looks: HeadingLooks): DecorationSet {
  return decorate(doc, place(doc, looks), looks.bodySize);
}

/**
 * `state` after `tr`: each look's heading position is mapped and the
 * decorations drawn again. Mapping the node decorations themselves drops
 * them when an edit touches the heading's edge (Enter at its end inserts
 * there), and the heading flashes unstyled until the next compile.
 */
function mapLooks(state: LookState, tr: Transaction): LookState {
  const placed = state.placed.flatMap(({ pos, look }) => {
    const mapped = tr.mapping.mapResult(pos, 1);
    return mapped.deleted ? [] : [{ pos: mapped.pos, look }];
  });
  return { placed, bodySize: state.bodySize, set: decorate(tr.doc, placed, state.bodySize) };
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
      new Plugin<LookState>({
        key: lookKey,
        state: {
          init: () => EMPTY,
          apply(tr, state) {
            const next = tr.getMeta(lookKey) as HeadingLooks | undefined;
            if (next) {
              const placed = place(tr.doc, next);
              return { placed, bodySize: next.bodySize, set: decorate(tr.doc, placed, next.bodySize) };
            }
            return tr.docChanged ? mapLooks(state, tr) : state;
          },
        },
        props: {
          decorations: (state) => lookKey.getState(state)?.set,
        },
      }),
    ];
  },
});
