/**
 * Links between pages. A page link is an ordinary link mark whose `href` is
 * `mycel://page/<id>`, so it round-trips as `#link("mycel://page/<id>")[..]`
 * and plain `typst` compiles it as a link. `@mycel/store` indexes the same
 * hrefs for "linked from".
 *
 * `PageLinks` marks links whose page is gone (a `page-link-missing` span
 * inside the link; style links by `href`), titles each with the page's
 * current title, opens the page on Ctrl/⌘-click, and offers a `[[` menu
 * that searches the workspace's pages and inserts a link to one.
 */
import { type Editor, Extension } from "@tiptap/core";
import type { Node as PmNode } from "@tiptap/pm/model";
import { type EditorState, Plugin, PluginKey } from "@tiptap/pm/state";
import { Decoration, DecorationSet } from "@tiptap/pm/view";
import type { SlashItem } from "./slash";
import { type TriggerMatch, type TriggerMenuOptions, textBeforeCaret, triggerMenuPlugin } from "./trigger-menu";

/** The `href` prefix of page links (the same as `@mycel/store`'s `PAGE_LINK_PREFIX`). */
export const PAGE_LINK_PREFIX = "mycel://page/";

/** The `href` of a link to page `id`. */
export function pageLinkHref(id: string): string {
  return `${PAGE_LINK_PREFIX}${id}`;
}

/** The page a link points at, if `href` is a page link. */
export function pageLinkId(href: unknown): string | undefined {
  if (typeof href !== "string" || !href.startsWith(PAGE_LINK_PREFIX)) return undefined;
  return href.slice(PAGE_LINK_PREFIX.length).split(/[?#]/)[0] || undefined;
}

/** A page the `[[` menu can link to. */
export interface LinkablePage {
  id: string;
  title: string;
  /** Where it is, e.g. `Thesis / Chapters`, shown as the item's hint. */
  location?: string;
}

/** The page links in `doc` with their positions, in document order. */
export function pageLinksInDoc(doc: PmNode): { id: string; from: number; to: number }[] {
  const links: { id: string; from: number; to: number }[] = [];
  doc.descendants((node, pos) => {
    if (!node.isText) return true;
    const id = pageLinkId(node.marks.find((m) => m.type.name === "link")?.attrs.href);
    if (!id) return false;
    const last = links.at(-1);
    // Adjacent text nodes (a link with bold in it) make one link.
    if (last && last.id === id && last.to === pos) last.to = pos + node.nodeSize;
    else links.push({ id, from: pos, to: pos + node.nodeSize });
    return false;
  });
  return links;
}

/** Pages matching `query` (every word in the title or location), best first: titles starting with the query lead. */
export function filterPages(query: string, pages: readonly LinkablePage[]): LinkablePage[] {
  const q = query.trim().toLowerCase();
  const words = q.split(/\s+/).filter(Boolean);
  const matches = pages.filter((p) => {
    const haystack = `${p.title} ${p.location ?? ""}`.toLowerCase();
    return words.every((w) => haystack.includes(w));
  });
  const starts = (p: LinkablePage) => (q && p.title.toLowerCase().startsWith(q) ? 0 : 1);
  return matches.sort((a, b) => starts(a) - starts(b));
}

/** The `[[query` before a collapsed caret. */
function queryAt(state: EditorState): TriggerMatch | undefined {
  const before = textBeforeCaret(state, 80);
  if (!before) return undefined;
  const match = /\[\[([^[\]\n￼]{0,60})$/.exec(before.text);
  if (!match) return undefined;
  return { text: match[0], query: match[1], from: before.pos - match[0].length, to: before.pos };
}

/** Replace `from..to` with `title` linked to page `id`, then a plain space. */
function insertLink(from: number, to: number, id: string, title: string): SlashItem["run"] {
  return (editor) =>
    editor
      .chain()
      .focus()
      .insertContentAt({ from, to }, [
        { type: "text", text: title || "Untitled", marks: [{ type: "link", attrs: { href: pageLinkHref(id) } }] },
        { type: "text", text: " " },
      ])
      .run();
}

/** Options of `PageLinks`. */
export interface PageLinksOptions extends TriggerMenuOptions {
  /** The pages that can be linked (not the open page itself). */
  pages: () => readonly LinkablePage[];
  /** Ctrl/⌘-click on a page link: open page `id`. */
  onOpen: (id: string) => void;
  /** Create a page titled `title` for the `[[` menu's "New page" item; returns its id. Omit to offer none. */
  createPage?: (title: string) => string | undefined;
}

/** How many pages the menu lists. */
const LIMIT = 30;

const pageLinksKey = new PluginKey<DecorationSet>("mycelPageLinks");
const pageLinkMenuKey = new PluginKey("mycelPageLinkMenu");

/** Page links in the editor (see the module docs). */
export const PageLinks = Extension.create<PageLinksOptions>({
  name: "mycelPageLinks",
  addOptions() {
    return { onChange: () => {}, listboxId: "slash-menu", pages: () => [], onOpen: () => {} };
  },
  addProseMirrorPlugins() {
    const { editor, options } = this;
    const decorate = (doc: PmNode) => {
      const pages = new Map(options.pages().map((p) => [p.id, p]));
      return DecorationSet.create(
        doc,
        pageLinksInDoc(doc).map(({ id, from, to }) => {
          const page = pages.get(id);
          return Decoration.inline(from, to, {
            class: page ? "page-link" : "page-link page-link-missing",
            title: page ? `${page.title} (Ctrl/⌘-click to open)` : "This page no longer exists",
          });
        }),
      );
    };
    const items = (found: TriggerMatch): SlashItem[] => {
      const list: SlashItem[] = filterPages(found.query, options.pages())
        .slice(0, LIMIT)
        .map((page) => ({
          id: `page:${page.id}`,
          label: page.title || "Untitled",
          hint: page.location ? `Page · ${page.location}` : "Page",
          keywords: page.location ?? "",
          run: insertLink(found.from, found.to, page.id, page.title),
        }));
      const title = found.query.trim();
      const { createPage } = options;
      if (createPage && title && !list.some((i) => i.label.toLowerCase() === title.toLowerCase())) {
        list.push({
          id: "page:new",
          label: `New page “${title}”`,
          hint: "Create and link",
          keywords: "",
          run: (target) => {
            const id = createPage(title);
            if (id) insertLink(found.from, found.to, id, title)(target);
          },
        });
      }
      return list;
    };
    return [
      new Plugin<DecorationSet>({
        key: pageLinksKey,
        state: {
          init: (_config, state) => decorate(state.doc),
          apply: (tr, prev) => (tr.docChanged || tr.getMeta(pageLinksKey) ? decorate(tr.doc) : prev),
        },
        props: {
          decorations: (state) => pageLinksKey.getState(state),
          handleClick(view, pos, event) {
            if (!(event.ctrlKey || event.metaKey)) return false;
            const $pos = view.state.doc.resolve(pos);
            const marks = [...$pos.marks(), ...($pos.nodeAfter?.marks ?? [])];
            const id = pageLinkId(marks.find((m) => m.type.name === "link")?.attrs.href);
            if (!id) return false;
            options.onOpen(id);
            return true;
          },
        },
      }),
      triggerMenuPlugin(pageLinkMenuKey, editor, options, queryAt, items),
    ];
  },
});

/** Redraw page links after the workspace's pages changed (titles, deletions). */
export function refreshPageLinks(editor: Editor): void {
  if (editor.isDestroyed) return;
  editor.view.dispatch(editor.state.tr.setMeta(pageLinksKey, true).setMeta("addToHistory", false));
}
