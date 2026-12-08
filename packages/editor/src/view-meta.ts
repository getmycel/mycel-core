/**
 * Plugin-state updates that arrive from outside the editor (a compile's
 * heading looks, renders, diagnostics…) without touching the document.
 */
import type { Editor } from "@tiptap/core";
import type { PluginKey } from "@tiptap/pm/state";
import type { EditorView } from "@tiptap/pm/view";

/**
 * Take in a selection the browser changed that ProseMirror hasn't read yet.
 * It reads the DOM selection on `selectionchange`, which fires after the key
 * that moved it; a transaction dispatched in between redraws the decorations
 * and writes ProseMirror's older selection back (prosemirror-view
 * `updateStateInner` → `domSel.sync`), so a Shift+Home a compile lands on is
 * lost. `domObserver.flush()` is what its own `selectionchange` handler runs;
 * it isn't in the typings, hence the guarded access.
 */
export function readPendingSelection(view: EditorView): void {
  const observer = (view as unknown as { domObserver?: { flush?: () => void } }).domObserver;
  observer?.flush?.();
}

/** Dispatch `value` under `key` for a plugin, outside the undo history, keeping a pending selection change. */
export function dispatchMeta(editor: Editor, key: PluginKey, value: unknown): void {
  if (editor.isDestroyed) return;
  readPendingSelection(editor.view);
  editor.view.dispatch(editor.state.tr.setMeta(key, value).setMeta("addToHistory", false));
}
