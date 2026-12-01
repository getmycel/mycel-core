/**
 * Typed Typst code: a paragraph holding a complete call such as
 * `#image("a.png")`, `#line()` or `#align(center)[hi]` is imported into
 * blocks when the caret leaves it (Enter, arrows, a click elsewhere).
 * Until then it stays editable text, so a call's `[body]` can still be typed
 * after its `(args)`.
 *
 * The conversion is its own undo step: one undo brings the text back, and
 * that exact text is then left alone. Editing it makes it eligible again.
 */
import { Extension, type JSONContent } from "@tiptap/core";
import { Fragment, type Node as PmNode } from "@tiptap/pm/model";
import { Plugin, PluginKey, type EditorState, type Transaction } from "@tiptap/pm/state";
import type { EditorView } from "@tiptap/pm/view";
import { yUndoPluginKey } from "@tiptap/y-tiptap";

/**
 * Whether `text` holds a Typst call (`#name(` or `#name[`, `#a.b(` too) and
 * every bracket it opens is closed. Quotes count only inside `(…)`, where
 * they start Typst strings; in prose and `[…]` bodies they are text.
 */
export function typedCall(text: string): boolean {
  const call = /(?:^|[\s([])#[\p{L}_][\p{L}\p{N}_-]*(?:\.[\p{L}_][\p{L}\p{N}_-]*)*[([]/u.exec(text);
  if (!call) return false;
  const closing: Record<string, string> = { "(": ")", "[": "]", "{": "}" };
  const stack: string[] = [];
  let string = false;
  for (let i = call.index; i < text.length; i++) {
    const c = text[i];
    if (c === "\\") {
      i++;
      continue;
    }
    if (string) {
      if (c === '"') string = false;
      continue;
    }
    const top = stack.at(-1);
    if (c === '"' && (top === "(" || top === "{")) string = true;
    else if (c in closing) stack.push(c);
    else if (c === ")" || c === "]" || c === "}") {
      if (!top || closing[top] !== c) return false;
      stack.pop();
    }
  }
  return !stack.length && !string;
}

/** The text of a paragraph made of plain text only (no atoms such as math or images). */
function plainParagraphText(node: PmNode | null | undefined): string | undefined {
  if (!node || node.type.name !== "paragraph" || !node.childCount) return undefined;
  let plain = true;
  node.forEach((child) => {
    if (!child.isText || child.marks.some((m) => m.type.name === "code")) plain = false;
  });
  return plain ? node.textContent : undefined;
}

/**
 * The text to import for the paragraph at `pos`, or `undefined` when it isn't
 * a candidate (not a plain paragraph, or no complete call in it).
 */
export function codeCandidate(doc: PmNode, pos: number): string | undefined {
  const text = plainParagraphText(doc.nodeAt(pos));
  return text !== undefined && typedCall(text) ? text : undefined;
}

/**
 * A transaction replacing the paragraph at `pos` (still holding `text`) with
 * the imported `blocks`, or `null` when the paragraph changed meanwhile, the
 * import made no difference, or the blocks can't go there (a list item must
 * start with a paragraph, for example).
 */
export function codeConversion(state: EditorState, pos: number, text: string, blocks: JSONContent): Transaction | null {
  const node = state.doc.nodeAt(pos);
  if (plainParagraphText(node) !== text || !node) return null;
  let content: Fragment;
  try {
    content = Fragment.fromJSON(state.schema, blocks.content ?? []);
  } catch {
    return null;
  }
  if (!content.size) return null;
  if (content.childCount === 1 && content.firstChild?.eq(node)) return null;
  const $pos = state.doc.resolve(pos);
  const index = $pos.index();
  if (!$pos.parent.canReplace(index, index + 1, content)) return null;
  return state.tr.replaceWith(pos, pos + node.nodeSize, content);
}

/** Position before the paragraph holding the selection head, if any. */
function paragraphAt(state: EditorState): number | null {
  const { $head } = state.selection;
  return $head.parent.type.name === "paragraph" ? $head.before() : null;
}

interface LeaveState {
  /** The paragraph the caret is in. */
  at: number | null;
  /** The paragraph the caret just left, set for one transaction. */
  left: number | null;
}

export const typstCodeKey = new PluginKey<LeaveState>("mycelTypstCode");

/** Options of `TypstCode`. */
export interface TypstCodeOptions {
  /** Import Typst source into a block document (`typstToBlocks`); `null` when it can't. */
  parse: ((source: string) => Promise<JSONContent | null>) | null;
}

/** Ends the current undo step, so the next change is undone on its own. */
function separateUndo(state: EditorState): void {
  yUndoPluginKey.getState(state)?.undoManager?.stopCapturing();
}

/** Converts typed Typst calls into blocks when the caret leaves their paragraph. */
export const TypstCode = Extension.create<TypstCodeOptions>({
  name: "mycelTypstCode",
  addOptions() {
    return { parse: null };
  },
  addProseMirrorPlugins() {
    const { options } = this;
    /** Texts converted before: after an undo they come back and are left alone. */
    const converted = new Set<string>();

    const convert = (view: EditorView, start: number) => {
      const parse = options.parse;
      const text = parse && codeCandidate(view.state.doc, start);
      if (!parse || !text || converted.has(text)) return;
      // Mapped through edits made while the engine works.
      const marker = { pos: start };
      pending.add(marker);
      const done = (blocks: JSONContent | null) => {
        pending.delete(marker);
        if (!blocks || view.isDestroyed) return;
        const tr = codeConversion(view.state, marker.pos, text, blocks);
        if (!tr) return;
        converted.add(text);
        separateUndo(view.state);
        view.dispatch(tr.setMeta("addToHistory", true));
        separateUndo(view.state);
      };
      void parse(text).then(done, () => done(null));
    };
    const pending = new Set<{ pos: number }>();

    return [
      new Plugin<LeaveState>({
        key: typstCodeKey,
        state: {
          init: (_config, state) => ({ at: paragraphAt(state), left: null }),
          apply(tr, prev, _old, state) {
            if (tr.docChanged) for (const marker of pending) marker.pos = tr.mapping.map(marker.pos);
            let at = prev.at;
            if (at !== null && tr.docChanged) {
              const mapped = tr.mapping.mapResult(at, 1);
              at = mapped.deleted ? null : mapped.pos;
            }
            const now = paragraphAt(state);
            return { at: now, left: at !== null && at !== now ? at : null };
          },
        },
        view: () => ({
          update(view, prevState) {
            const left = typstCodeKey.getState(view.state)?.left;
            if (left == null || view.state === prevState || !view.editable) return;
            convert(view, left);
          },
        }),
      }),
    ];
  },
});
