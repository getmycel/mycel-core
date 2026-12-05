/**
 * Blocks shown as they render: math, raw Typst and calls without a body
 * display their area of the compiled page instead of their source, so a
 * live `@mycel/sdk` plugin or a `#line()` looks in the editor the way it
 * looks in the PDF. Clicking still opens the source.
 *
 * The host crops the real page render (not a separate compile per block), so
 * template styles, counters and references are right. It calls
 * `setBlockRenders` after each successful compile with, per block, the page
 * images and the rectangles to show; node views read them from a node
 * decoration (see `blockRenderOf`). Edits move the decorations along with
 * their blocks until the next compile replaces them.
 */
import { type Editor, Extension } from "@tiptap/core";
import type { Node as PmNode } from "@tiptap/pm/model";
import { Plugin, PluginKey } from "@tiptap/pm/state";
import { Decoration, DecorationSet, type DecorationSource } from "@tiptap/pm/view";
import { posAtPath } from "./reveal";

/** One piece of a block's rendering: a rectangle of a page image, in points. */
export interface RenderCrop {
  /** The page image (an object URL of the page SVG, for example). */
  url: string;
  /** The page's width in points, to scale the image. */
  pageWidth: number;
  x: number;
  y: number;
  width: number;
  height: number;
  /**
   * The image has its own paper (a template's page fill). Without it the
   * image is transparent ink, shown over the editor's background.
   */
  opaque?: boolean;
  /**
   * The crop is a whole page the block filled (a template's cover or title
   * page). Such blocks show as a row of page thumbnails.
   */
  page?: boolean;
}

/** The rendering of the block at `path`: one crop per page it reaches. */
export interface BlockRender {
  path: readonly number[];
  crops: readonly RenderCrop[];
}

const renderKey = new PluginKey<DecorationSet>("mycelBlockRenders");

/** Spec key of the node decorations carrying a block's crops. */
const SPEC = "mycelRender";

/** The decorations for `renders` on `doc`; stale paths and empty renders are skipped. */
export function renderDecorations(doc: PmNode, renders: readonly BlockRender[]): DecorationSet {
  const decorations: Decoration[] = [];
  for (const render of renders) {
    if (!render.crops.length) continue;
    const pos = posAtPath(doc, render.path);
    const node = pos === undefined ? null : doc.nodeAt(pos);
    if (pos === undefined || !node) continue;
    decorations.push(Decoration.node(pos, pos + node.nodeSize, {}, { [SPEC]: render.crops }));
  }
  return DecorationSet.create(doc, decorations);
}

/** Replace the renders shown in the editor (an empty list clears them). */
export function setBlockRenders(editor: Editor, renders: readonly BlockRender[]): void {
  if (editor.isDestroyed) return;
  const current = renderKey.getState(editor.state);
  if (!renders.length && (!current || current === DecorationSet.empty)) return;
  editor.view.dispatch(editor.state.tr.setMeta(renderKey, renders).setMeta("addToHistory", false));
}

/** The crops a node view's decorations carry, if any. */
export function blockRenderOf(decorations: readonly Decoration[] | DecorationSource | undefined): readonly RenderCrop[] | undefined {
  if (!Array.isArray(decorations)) return undefined;
  for (const decoration of decorations as readonly Decoration[]) {
    const crops = (decoration.spec as Record<string, unknown> | undefined)?.[SPEC];
    if (Array.isArray(crops) && crops.length) return crops as RenderCrop[];
  }
  return undefined;
}

/** A key that changes when the crops would draw differently. */
export function cropsKey(crops: readonly RenderCrop[] | undefined): string {
  return crops ? crops.map((c) => `${c.url} ${c.x} ${c.y} ${c.width} ${c.height}`).join("|") : "";
}

/**
 * CSS pixels per point at which a crop's text is the editor's size (10 pt
 * body text at 16 px): crops are shown at most this large, and the host lays
 * rendered blocks out for an editor column this many pixels per point wide.
 */
export const RENDER_PT = 1.6;

/**
 * The element showing `crops`, stacked (a block across pages has one per
 * page). Each crop keeps its aspect ratio and fills the available width, up
 * to `--render-pt` CSS pixels per point, so a narrow column isn't blown up
 * past the editor's text size; all sizes are percentages of that width, so
 * it scales with the editor. Whole pages (`RenderCrop.page`) are a row of
 * thumbnails instead.
 */
export function renderElement(crops: readonly RenderCrop[]): HTMLElement {
  const root = document.createElement("span");
  root.className = "block-render";
  const pages = crops.length > 0 && crops.every((crop) => crop.page);
  if (pages) root.dataset.pages = "";
  for (const crop of crops) {
    if (crop.width <= 0 || crop.height <= 0) continue;
    const frame = document.createElement("span");
    frame.className = "block-render-crop";
    if (crop.opaque) frame.dataset.opaque = "";
    frame.style.aspectRatio = `${crop.width} / ${crop.height}`;
    if (!pages) frame.style.maxInlineSize = `min(100%, calc(${crop.width} * var(--render-pt, ${RENDER_PT}px)))`;
    const image = document.createElement("img");
    image.src = crop.url;
    image.alt = "";
    image.draggable = false;
    // Percent margins are relative to the frame's width, like the image's width.
    image.style.width = `${(crop.pageWidth / crop.width) * 100}%`;
    image.style.marginLeft = `${(-crop.x / crop.width) * 100}%`;
    image.style.marginTop = `${(-crop.y / crop.width) * 100}%`;
    frame.append(image);
    root.append(frame);
  }
  return root;
}

/** The latest swap asked for per container; older ones are dropped. */
const swaps = new WeakMap<HTMLElement, number>();

/**
 * Shows `crops` in `target` without a flash. A crop is a slice of its page's
 * image, so typing anywhere on that page gives the block a new image URL
 * even when the block looks the same; swapping the `<img>` at once would show
 * it blank while the new image decodes. Instead the new rendering is built
 * off-screen, decoded, then swapped in (the first rendering goes in at once).
 * A swap is dropped if a newer one was asked for, or if something else
 * replaced the target's content meanwhile (the user opened the source).
 */
export function showRender(target: HTMLElement, crops: readonly RenderCrop[]): void {
  const next = renderElement(crops);
  const current = target.querySelector(":scope > .block-render");
  const ticket = (swaps.get(target) ?? 0) + 1;
  swaps.set(target, ticket);
  if (!current) {
    target.replaceChildren(next);
    return;
  }
  const decoded = [...next.querySelectorAll("img")].map((img) => img.decode().catch(() => undefined));
  void Promise.all(decoded).then(() => {
    if (swaps.get(target) !== ticket || current.parentNode !== target) return;
    target.replaceChildren(next);
  });
}

/** Keeps the renders set with `setBlockRenders` on their blocks. */
export const BlockRenders = Extension.create({
  name: "blockRenders",
  addProseMirrorPlugins() {
    return [
      new Plugin<DecorationSet>({
        key: renderKey,
        state: {
          init: () => DecorationSet.empty,
          apply(tr, set) {
            const next: unknown = tr.getMeta(renderKey);
            if (Array.isArray(next)) return renderDecorations(tr.doc, next as BlockRender[]);
            return tr.docChanged ? set.map(tr.mapping, tr.doc) : set;
          },
        },
        props: {
          decorations: (state) => renderKey.getState(state),
        },
      }),
    ];
  },
});
