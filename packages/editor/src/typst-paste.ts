/**
 * Pasting Typst source: plain text that looks like Typst markup is imported
 * into blocks (headings, lists, math, function calls) instead of being
 * inserted as literal text. Shift (Mod-Shift-V) pastes it as plain text.
 *
 * The import itself runs in the host's engine (`typstToBlocks`), so it is
 * asynchronous: the selection is replaced right away and the blocks go
 * where it was, mapped through any edits made in between.
 */
import { Extension, type JSONContent } from "@tiptap/core";
import { Fragment, Slice } from "@tiptap/pm/model";
import { Plugin, PluginKey } from "@tiptap/pm/state";
import type { EditorView } from "@tiptap/pm/view";

/**
 * Whether pasted plain text reads as Typst markup rather than prose: a line
 * starting with a heading, list, term or code marker (`= `, `- `, `+ `,
 * `/ `, `#`), display math, a raw block, or inline markup that Typst would
 * interpret (`*bold*`, `$x$`, `#fn(..)`, `<label>`).
 */
export function looksLikeTypst(text: string): boolean {
  if (/^(?:={1,6}|[-+/]) \S/m.test(text)) return true;
  if (/^#[a-z]/m.test(text) || /^```/m.test(text) || /^\$ .*\$$/m.test(text)) return true;
  if (/(?:^|\s)#[a-z][\w-]*[([.]/i.test(text)) return true;
  if (/(?:^|[\s(])\*[^*\s](?:[^*\n]*[^*\s])?\*(?=$|[\s.,;:!?)])/m.test(text)) return true;
  if (/(?:^|[\s(])\$[^$\s](?:[^$\n]*[^$\s])?\$(?=$|[\s.,;:!?)])/m.test(text)) return true;
  return /<[a-z][\w:-]*>(?:\s|$)/m.test(text);
}

/** Options of `TypstPaste`. */
export interface TypstPasteOptions {
  /** Import Typst source into a block document (`typstToBlocks`); `null` when it can't. */
  parse: ((source: string) => Promise<JSONContent | null>) | null;
}

const pasteKey = new PluginKey("mycelTypstPaste");

/** Insert the parsed blocks at `pos`, opening the edges so a single paragraph merges inline. */
function insertBlocks(view: EditorView, pos: number, doc: JSONContent): void {
  const content = Fragment.fromJSON(view.state.schema, doc.content ?? []);
  if (!content.size) return;
  const slice = Slice.maxOpen(content);
  const tr = view.state.tr.replaceRange(pos, pos, slice).scrollIntoView();
  view.dispatch(tr);
}

/** Imports pasted Typst source into blocks; see `looksLikeTypst`. */
export const TypstPaste = Extension.create<TypstPasteOptions>({
  name: "mycelTypstPaste",
  addOptions() {
    return { parse: null };
  },
  addProseMirrorPlugins() {
    const { options } = this;
    // ProseMirror only tells `clipboardTextParser` about Shift; the key
    // state is tracked here instead.
    let shift = false;
    /** Paste points waiting for the engine. */
    const pending = new Set<{ pos: number }>();
    return [
      new Plugin({
        key: pasteKey,
        state: {
          init: () => null,
          apply(tr) {
            if (tr.docChanged) for (const marker of pending) marker.pos = tr.mapping.map(marker.pos);
            return null;
          },
        },
        props: {
          handleKeyDown(_view, event) {
            shift = event.shiftKey;
            return false;
          },
          handleDOMEvents: {
            // A paste from the context menu comes after Shift was let go.
            keyup(_view, event) {
              shift = event.shiftKey;
              return false;
            },
          },
          handlePaste(view, event) {
            const parse = options.parse;
            const data = event.clipboardData;
            const plainOnly = shift;
            shift = false;
            if (!parse || !data || plainOnly) return false;
            // HTML or files come from a richer source; ProseMirror handles those.
            if (data.types.includes("text/html") || data.files.length) return false;
            const text = data.getData("text/plain");
            const parent = view.state.selection.$from.parent;
            if (!text.trim() || parent.type.spec.code || !looksLikeTypst(text)) return false;
            event.preventDefault();
            view.dispatch(view.state.tr.deleteSelection());
            // The paste point, mapped through edits made while the engine works.
            const marker = { pos: view.state.selection.from };
            pending.add(marker);
            const done = (doc: JSONContent | null) => {
              pending.delete(marker);
              if (view.isDestroyed) return;
              const pos = Math.min(marker.pos, view.state.doc.content.size);
              if (doc) insertBlocks(view, pos, doc);
              else view.dispatch(view.state.tr.insertText(text, pos));
            };
            void parse(text).then(done, () => done(null));
            return true;
          },
        },
      }),
    ];
  },
});
