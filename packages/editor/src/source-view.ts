/**
 * Editable node views for the "source" atoms: math (`src`) and raw Typst
 * (`source`). Framework-free DOM, so any host (Vue, plain, tests) can use them.
 *
 * The node shows its source as a button (a block shows its rendering instead
 * once the host has one, see `BlockRenders`); clicking it, or pressing Enter while
 * the node is selected, swaps in a textarea. Escape cancels, blur or Mod-Enter
 * commits (inline: Enter commits too). Committing an empty inline node
 * deletes it.
 *
 * A block keeps its rendering above the textarea while it is edited, and the
 * source goes into the document shortly after each pause in typing, so the
 * rendering follows the edit. Escape puts the original source back.
 */
import type { Editor, NodeViewRenderer, NodeViewRendererProps } from "@tiptap/core";
import type { Node as PmNode } from "@tiptap/pm/model";
import { NodeSelection, TextSelection } from "@tiptap/pm/state";
import type { Decoration } from "@tiptap/pm/view";
import { type RenderCrop, blockRenderOf, cropsKey, renderElement } from "./block-render";
import type { RawDisplay } from "./raw-kind";
import { type ResolvedReference, referenceOf, referenceText } from "./references";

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
  /**
   * A friendlier display for sources that draw nothing (see `rawDisplay`):
   * comments as notes, imports as a "uses …" line. Used when there's no render.
   */
  describe?: (source: string) => RawDisplay | undefined;
}

/** Custom DOM event asking a source view to open its editor. */
export const OPEN_SOURCE_EDITOR = "mycel:edit-source";

/** How long typing pauses before a block's source goes into the document (and recompiles). */
const LIVE_DELAY = 300;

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
  /** What an inline `@key` points at (see `References`). */
  private reference: ResolvedReference | undefined;
  /** The source when the editor opened, put back by Escape. */
  private original = "";
  /** Pending live update of a block's source. */
  private liveTimer: ReturnType<typeof setTimeout> | undefined;

  constructor(
    private readonly props: NodeViewRendererProps,
    private readonly options: SourceViewOptions,
  ) {
    this.node = props.node;
    this.crops = options.inline ? undefined : blockRenderOf(props.decorations);
    this.reference = options.inline ? referenceOf(props.decorations) : undefined;
    const doc = document;
    this.dom = doc.createElement(options.inline ? "span" : "div");
    this.dom.dataset.sourceView = props.node.type.name;
    this.button = doc.createElement("button");
    this.button.type = "button";
    this.button.className = "source-display";
    // While editing, the rendering above is only to look at: keep the textarea focused.
    this.button.addEventListener("mousedown", (event) => {
      if (this.field) event.preventDefault();
    });
    this.button.addEventListener("click", (event) => {
      // Ctrl/⌘-click on a reference jumps to its target (`References`) instead.
      if ((event.ctrlKey || event.metaKey) && this.reference?.target?.path) return;
      this.open();
    });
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
    const { source, crops, reference } = this;
    const described = source && !crops ? this.options.describe?.(source) : undefined;
    if (source && crops) this.button.replaceChildren(renderElement(crops));
    else if (reference) this.button.textContent = referenceText(reference);
    else if (described) this.button.textContent = described.text;
    else this.button.textContent = source ? (this.options.display?.(source) ?? source) : this.options.placeholder;
    this.button.classList.toggle("has-render", Boolean(source && crops));
    if (reference) this.button.dataset.kind = reference.target ? `ref-${reference.target.kind}` : "ref-unknown";
    else if (described) this.button.dataset.kind = described.kind;
    else delete this.button.dataset.kind;
    this.button.title = reference
      ? reference.target
        ? `${reference.target.detail}${reference.target.path ? " (Ctrl/⌘-click to go there)" : ""}\n@${reference.key}`
        : `Nothing is labelled ${reference.key}, and the bibliography has no such entry`
      : "";
    this.button.classList.toggle("is-empty", !source);
    this.button.setAttribute(
      "aria-label",
      reference
        ? `Reference to ${referenceText(reference)} (@${reference.key}), edit`
        : `${this.options.label}: ${source || "empty"}, edit`,
    );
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
    if (!this.options.inline) field.addEventListener("input", () => this.scheduleLive());
    // WebKitGTK and Firefox lack `field-sizing: content`: grow the textarea by hand.
    if (!CSS.supports("field-sizing", "content")) {
      const grow = () => {
        field.style.height = "auto";
        field.style.height = `${field.scrollHeight + 2}px`;
      };
      field.addEventListener("input", grow);
      queueMicrotask(grow);
    }
    this.field = field;
    this.original = this.source;
    // A block's rendering stays above the source while it is edited.
    const keepRender = !this.options.inline && Boolean(this.source && this.crops);
    this.button.hidden = !keepRender;
    this.button.tabIndex = keepRender ? -1 : 0;
    this.dom.classList.toggle("is-editing", true);
    this.dom.append(field);
    field.focus();
    field.select();
  }

  /** Puts the textarea's source into the document after a pause, so the block recompiles. */
  private scheduleLive() {
    clearTimeout(this.liveTimer);
    this.liveTimer = setTimeout(() => {
      this.liveTimer = undefined;
      const field = this.field;
      const pos = this.props.getPos();
      if (!field || typeof pos !== "number" || field.value === this.source) return;
      const { view } = this.props.editor;
      view.dispatch(view.state.tr.setNodeMarkup(pos, undefined, { ...this.node.attrs, [this.options.attr]: field.value }));
    }, LIVE_DELAY);
  }

  private onKey(event: KeyboardEvent) {
    const field = event.currentTarget;
    if (event.key === "Escape") {
      event.preventDefault();
      this.close(false);
    } else if (event.key === "Tab" && !event.shiftKey && !event.ctrlKey && !event.metaKey && !event.altKey && !this.options.inline) {
      // Code indents with Tab (Shift+Tab, or Escape then Tab, still leaves the field).
      event.preventDefault();
      if (field instanceof HTMLTextAreaElement) {
        field.setRangeText("  ", field.selectionStart, field.selectionEnd, "end");
        field.dispatchEvent(new Event("input"));
      }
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
    clearTimeout(this.liveTimer);
    this.liveTimer = undefined;
    this.field = undefined;
    field.remove();
    this.button.hidden = false;
    this.button.tabIndex = 0;
    this.dom.classList.remove("is-editing");

    const { editor } = this.props;
    const pos = this.props.getPos();
    if (typeof pos !== "number") return;
    // Escape undoes the live updates too: back to the source the editor opened with.
    const value = commit ? field.value : this.original;
    commit ||= value !== this.source;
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
    const reference = this.options.inline ? referenceOf(decorations) : undefined;
    const refKey = (r: ResolvedReference | undefined) => (r ? `${referenceText(r)}|${r.target?.kind}|${r.target?.detail}` : "");
    const changed =
      node !== this.node || cropsKey(crops) !== cropsKey(this.crops) || refKey(reference) !== refKey(this.reference);
    const cropsChanged = cropsKey(crops) !== cropsKey(this.crops);
    this.node = node;
    this.crops = crops;
    this.reference = reference;
    if (!this.field && changed) this.render();
    // While editing, the rendering above the source follows the live updates.
    else if (this.field && cropsChanged && crops && !this.options.inline) {
      this.button.replaceChildren(renderElement(crops));
      this.button.classList.add("has-render");
      this.button.hidden = false;
      this.button.tabIndex = -1;
    }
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
    clearTimeout(this.liveTimer);
    this.field = undefined;
  }
}
