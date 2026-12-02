/**
 * Inline formatting for the host's bubble menu: which marks the selection
 * has, the link under it, and the link commands. The marks are the ones the
 * Rust model serializes (`crates/doc-model/src/model.rs`).
 */
import { type Editor, Extension, getMarkRange } from "@tiptap/core";
import { type EditorState, TextSelection } from "@tiptap/pm/state";

/** Marks the bubble menu toggles, in its order. */
export const FORMAT_MARKS = ["bold", "italic", "underline", "strike", "highlight", "code"] as const;
export type FormatMark = (typeof FORMAT_MARKS)[number];

/** What the selection looks like, for the bubble menu. */
export interface FormatState {
  /** Selected text (not a node, not empty) where marks are allowed. */
  canFormat: boolean;
  /** Marks active on the whole selection (or at the caret). */
  active: Record<FormatMark, boolean>;
  /** The `href` of the link at the selection, if any. */
  link: string | null;
  /** The selection's text colour (Typst code, e.g. `purple`), if it has one. */
  color: string | null;
  /** The selection is a caret (nothing selected). */
  empty: boolean;
  from: number;
  to: number;
}

/** The format state of `editor`'s current selection. */
export function formatState(editor: Editor): FormatState {
  const { selection } = editor.state;
  const parent = selection.$from.parent;
  const canFormat =
    !selection.empty &&
    selection instanceof TextSelection &&
    parent.isTextblock &&
    parent.type.name !== "codeBlock" &&
    editor.state.doc.textBetween(selection.from, selection.to).trim().length > 0;
  const active = Object.fromEntries(
    FORMAT_MARKS.map((mark) => [mark, editor.isActive(mark)]),
  ) as Record<FormatMark, boolean>;
  const href: unknown = editor.getAttributes("link").href;
  const color: unknown = editor.getAttributes("color").color;
  return {
    canFormat,
    active,
    link: typeof href === "string" && editor.isActive("link") ? href : null,
    color: typeof color === "string" && editor.isActive("color") ? color : null,
    empty: selection.empty,
    from: selection.from,
    to: selection.to,
  };
}

/** The range of the link at the caret, so editing a link needs no selection. */
export function linkRange(state: EditorState): { from: number; to: number } | undefined {
  const type = state.schema.marks.link;
  if (!type) return undefined;
  const { $from, empty, from, to } = state.selection;
  if (!empty) return { from, to };
  return getMarkRange($from, type) ?? undefined;
}

/**
 * Typed URLs often lack a scheme (`example.com`); mailto and anchors are
 * kept. The link extension itself refuses unsafe schemes (`javascript:`).
 */
export function normalizeHref(input: string): string {
  const href = input.trim();
  if (!href) return "";
  if (/^[a-z][a-z0-9+.-]*:/i.test(href) || href.startsWith("#") || href.startsWith("/")) return href;
  if (/^[^\s@/]+@[^\s@/]+\.[^\s@/]+$/.test(href)) return `mailto:${href}`;
  return `https://${href}`;
}

/**
 * Set (or with an empty `href`, remove) the link on the selection, or on the
 * whole link at the caret. Returns whether anything changed.
 */
export function applyLink(editor: Editor, input: string): boolean {
  const range = linkRange(editor.state);
  if (!range || range.from === range.to) return false;
  const href = normalizeHref(input);
  const chain = editor.chain().focus().setTextSelection(range).extendMarkRange("link");
  if (!href) return chain.unsetLink().run();
  return chain.setLink({ href }).setTextSelection(range.to).run();
}

/** Options of `LinkShortcut`. */
export interface LinkShortcutOptions {
  /** Mod-K: the host opens its link editor for the selection. */
  onRequest: () => void;
}

/**
 * Mod-K asks the host to edit the link. Only with text selected or the caret
 * in a link; otherwise the key does nothing (and the browser keeps it).
 */
export const LinkShortcut = Extension.create<LinkShortcutOptions>({
  name: "mycelLinkShortcut",
  addOptions() {
    return { onRequest: () => {} };
  },
  addKeyboardShortcuts() {
    return {
      "Mod-k": ({ editor }) => {
        const { canFormat, link } = formatState(editor);
        if (!canFormat && !link) return false;
        this.options.onRequest();
        return true;
      },
    };
  },
});
