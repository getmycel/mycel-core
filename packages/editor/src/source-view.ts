/**
 * Editable node views for the "source" atoms: math (`src`) and raw Typst
 * (`source`). Framework-free DOM, so any host (Vue, plain, tests) can use them.
 *
 * The node shows its source as a button (a block shows its rendering instead
 * once the host has one, see `BlockRenders`); clicking it, or pressing Enter while
 * the node is selected, swaps in a textarea. Escape cancels, blur or Mod-Enter
 * commits (inline: Enter commits too). Committing an empty inline node
 * deletes it.
 */
import type { Editor, NodeViewRenderer, NodeViewRendererProps } from "@tiptap/core";
import type { Node as PmNode } from "@tiptap/pm/model";
import { NodeSelection, TextSelection } from "@tiptap/pm/state";
import type { Decoration } from "@tiptap/pm/view";
import { type RenderCrop, blockRenderOf, cropsKey, renderElement } from "./block-render";

/** How one atom type displays and edits its source. */
export interface SourceViewOptions {
  /** Attribute holding the Typst source. */
  attr: "src" | "source";
  inline: boolean;
  /** Accessible name of the editor, e.g. "Math". */
  label: string;
  /** Text shown when the source is empty. */
  placeholder: string;
  /** Decorates the source for display, e.g. adds `$` delimiters. */
  display?: (source: string) => string;
}

/** Custom DOM event asking a source view to open its editor. */
export const OPEN_SOURCE_EDITOR = "mycel:edit-source";

/** Builds a node view renderer for one source atom type. */
export function sourceNodeView(options: SourceViewOptions): NodeViewRenderer {
  return (props) => new SourceView(props, options);
}

/** Opens the source editor of the selected node, if it is a source atom. Returns whether it did. */
export function openSelectedSource(editor: Editor): boolean {
  const { selection } = editor.state;
  if (!(selection instanceof NodeSelection)) return false;
  const dom = editor.view.nodeDOM(selection.from);
  if (!(dom instanceof HTMLElement) || !dom.matches("[data-source-view]")) return false;
  dom.dispatchEvent(new CustomEvent(OPEN_SOURCE_EDITOR));
  return true;
}

class SourceView {
  readonly dom: HTMLElement;
  private readonly button: HTMLButtonElement;
  private field: HTMLTextAreaElement | undefined;
  private node: PmNode;
  /** The block's area of the page render, when the host has one. */
  private crops: readonly RenderCrop[] | undefined;

  constructor(
    private readonly props: NodeViewRendererProps,
    private readonly options: SourceViewOptions,
  ) {
    this.node = props.node;
    this.crops = options.inline ? undefined : blockRenderOf(props.decorations);
    const doc = document;
    this.dom = doc.createElement(options.inline ? "span" : "div");
    this.dom.dataset.sourceView = props.node.type.name;
    this.button = doc.createElement("button");
    this.button.type = "button";
    this.button.className = "source-display";
    this.button.addEventListener("click", () => this.open());
    this.dom.append(this.button);
    this.dom.addEventListener(OPEN_SOURCE_EDITOR, () => this.open());
    this.render();
    // A freshly inserted empty node (input rule, slash menu) starts in edit mode.
    if (!this.source && props.editor.isFocused) queueMicrotask(() => this.open());
  }

  private get source(): string {
    return String(this.node.attrs[this.options.attr] ?? "");
  }

  private render() {
    const { source, crops } = this;
    if (source && crops) this.button.replaceChildren(renderElement(crops));
    else this.button.textContent = source ? (this.options.display?.(source) ?? source) : this.options.placeholder;
    this.button.classList.toggle("has-render", Boolean(source && crops));
    this.button.classList.toggle("is-empty", !source);
    this.button.setAttribute("aria-label", `${this.options.label}: ${source || "empty"}, edit`);
  }

  private open() {
    if (this.field || !this.props.editor.isEditable) return;
    const field = document.createElement("textarea");
    field.className = "source-field";
    field.value = this.source;
    field.spellcheck = false;
    field.rows = 1;
    field.setAttribute("aria-label", this.options.label);
    field.addEventListener("keydown", (event) => this.onKey(event));
    field.addEventListener("blur", () => this.close(true));
    this.field = field;
    this.button.hidden = true;
    this.dom.append(field);
    field.focus();
    field.select();
  }

  private onKey(event: KeyboardEvent) {
    if (event.key === "Escape") {
      event.preventDefault();
      this.close(false);
    } else if (event.key === "Enter" && (event.metaKey || event.ctrlKey || this.options.inline)) {
      event.preventDefault();
      // IME: the Enter that confirms a composition must not commit.
      if (event.isComposing || event.keyCode === 229) return;
      this.close(true);
    }
  }

  /** Closes the editor, committing its value or not, and returns focus to the document. */
  private close(commit: boolean) {
    const field = this.field;
    if (!field) return;
    this.field = undefined;
    field.remove();
    this.button.hidden = false;

    const { editor } = this.props;
    const pos = this.props.getPos();
    if (typeof pos !== "number") return;
    const value = field.value;
    const tr = editor.state.tr;
    if (commit && !value.trim() && this.options.inline) {
      tr.delete(pos, pos + this.node.nodeSize);
      tr.setSelection(TextSelection.create(tr.doc, pos));
    } else {
      if (commit && value !== this.source) {
        tr.setNodeMarkup(pos, undefined, { ...this.node.attrs, [this.options.attr]: value });
      }
      // Caret right after the node, so typing continues naturally. For a block,
      // that's an empty paragraph below it (reused if one is already there).
      const after = pos + this.node.nodeSize;
      if (this.options.inline) {
        tr.setSelection(TextSelection.create(tr.doc, after));
      } else {
        const next = tr.doc.resolve(after).nodeAfter;
        if (!next?.isTextblock || next.content.size > 0) {
          const paragraph = editor.schema.nodes.paragraph?.create();
          if (paragraph) tr.insert(after, paragraph);
        }
        tr.setSelection(TextSelection.near(tr.doc.resolve(after + 1)));
      }
    }
    editor.view.dispatch(tr);
    editor.view.focus();
  }

  update(node: PmNode, decorations: readonly Decoration[]): boolean {
    if (node.type !== this.node.type) return false;
    const crops = this.options.inline ? undefined : blockRenderOf(decorations);
    const changed = node !== this.node || cropsKey(crops) !== cropsKey(this.crops);
    this.node = node;
    this.crops = crops;
    if (!this.field && changed) this.render();
    return true;
  }

  selectNode() {
    this.dom.classList.add("ProseMirror-selectednode");
  }

  deselectNode() {
    this.dom.classList.remove("ProseMirror-selectednode");
  }

  /** Keys and clicks inside the textarea belong to it, not to ProseMirror. */
  stopEvent(event: Event): boolean {
    return event.target instanceof HTMLTextAreaElement || event.type === OPEN_SOURCE_EDITOR;
  }

  ignoreMutation(): boolean {
    return true;
  }

  destroy() {
    this.field = undefined;
  }
}
