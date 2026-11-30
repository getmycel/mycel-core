/**
 * Compile diagnostics shown on the blocks they point at: the block gets a
 * `mycel-diagnostic-{error,warning}` class and the message is shown after it.
 *
 * The host maps each diagnostic to a block path (`BlockSpan.path` from
 * `@mycel/engine`) and calls `setBlockDiagnostics` after every compile. Until
 * the next compile, edits move the decorations along with their blocks.
 */
import { type Editor, Extension } from "@tiptap/core";
import type { Node as PmNode } from "@tiptap/pm/model";
import { Plugin, PluginKey } from "@tiptap/pm/state";
import { Decoration, DecorationSet } from "@tiptap/pm/view";
import { posAtPath } from "./reveal";

/** A diagnostic attached to the block at `path` (child indices from the root). */
export interface BlockDiagnostic {
  path: readonly number[];
  severity: "error" | "warning";
  message: string;
}

const diagnosticsKey = new PluginKey<DecorationSet>("mycelBlockDiagnostics");

/** One message element per block, listing every diagnostic that points at it. */
function messageWidget(items: readonly BlockDiagnostic[]): () => HTMLElement {
  return () => {
    const note = document.createElement("div");
    note.className = "mycel-diagnostic-message";
    note.contentEditable = "false";
    note.setAttribute("role", "note");
    for (const item of items) {
      const line = document.createElement("p");
      line.dataset.severity = item.severity;
      line.textContent = `${item.severity === "error" ? "Error" : "Warning"}: ${item.message}`;
      note.append(line);
    }
    return note;
  };
}

/** The decorations for `diagnostics` on `doc`; stale paths are skipped. */
export function diagnosticDecorations(doc: PmNode, diagnostics: readonly BlockDiagnostic[]): DecorationSet {
  const byPos = new Map<number, BlockDiagnostic[]>();
  for (const diagnostic of diagnostics) {
    const pos = posAtPath(doc, diagnostic.path);
    if (pos === undefined) continue;
    const list = byPos.get(pos) ?? [];
    list.push(diagnostic);
    byPos.set(pos, list);
  }
  const decorations: Decoration[] = [];
  for (const [pos, items] of byPos) {
    const node = doc.nodeAt(pos);
    if (!node) continue;
    const severity = items.some((item) => item.severity === "error") ? "error" : "warning";
    const end = pos + node.nodeSize;
    decorations.push(
      Decoration.node(pos, end, { class: `mycel-diagnostic mycel-diagnostic-${severity}` }),
      // After the block: a widget inside it would sit in its editable text.
      Decoration.widget(end, messageWidget(items), {
        side: -1,
        ignoreSelection: true,
        key: `diagnostic-${pos}-${items.map((item) => item.message).join("\n")}`,
      }),
    );
  }
  return DecorationSet.create(doc, decorations);
}

/** Replace the diagnostics shown in the editor (an empty list clears them). */
export function setBlockDiagnostics(editor: Editor, diagnostics: readonly BlockDiagnostic[]): void {
  if (editor.isDestroyed) return;
  const current = diagnosticsKey.getState(editor.state);
  if (!diagnostics.length && (!current || current === DecorationSet.empty)) return;
  editor.view.dispatch(editor.state.tr.setMeta(diagnosticsKey, diagnostics).setMeta("addToHistory", false));
}

/** Shows the diagnostics set with `setBlockDiagnostics`. */
export const BlockDiagnostics = Extension.create({
  name: "blockDiagnostics",
  addProseMirrorPlugins() {
    return [
      new Plugin<DecorationSet>({
        key: diagnosticsKey,
        state: {
          init: () => DecorationSet.empty,
          apply(tr, set) {
            const next: unknown = tr.getMeta(diagnosticsKey);
            if (Array.isArray(next)) return diagnosticDecorations(tr.doc, next as BlockDiagnostic[]);
            return tr.docChanged ? set.map(tr.mapping, tr.doc) : set;
          },
        },
        props: {
          decorations: (state) => diagnosticsKey.getState(state),
        },
      }),
    ];
  },
});
