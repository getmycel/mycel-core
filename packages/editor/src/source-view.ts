/**
 * Editable node views for the "source" atoms: math (`src`) and raw Typst
 * (`source`). Framework-free DOM, so any host (Vue, plain, tests) can use them.
 *
 * The node shows its source as a button (a block shows its rendering instead
 * once the host has one, see `BlockRenders`); clicking it, or pressing Enter while
 * the node is selected, swaps in a source field (a textarea, or the host's, see
 * `SourceFieldHost`). Escape cancels, blur or Mod-Enter
 * commits (inline: Enter commits too). Committing an empty inline node
 * deletes it.
 *
 * A block keeps its rendering above the field while it is edited, and the
 * source goes into the document shortly after each pause in typing, so the
 * rendering follows the edit. Escape puts the original source back.
 */
import { type Editor, Extension, type NodeViewRenderer, type NodeViewRendererProps } from "@tiptap/core";
import type { Node as PmNode } from "@tiptap/pm/model";
import { NodeSelection, Selection, TextSelection } from "@tiptap/pm/state";
import type { Decoration } from "@tiptap/pm/view";
import { type RenderCrop, blockRenderOf, cropsKey, showRender } from "./block-render";
import type { RawDisplay } from "./raw-kind";
import { type ResolvedReference, referenceOf, referenceText } from "./references";
import { isTableCall, openTableAsBlocks } from "./table";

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

/** Where a source atom's Typst is typed while its editor is open. */
export interface SourceField {
  /** The element to insert. */
  readonly dom: HTMLElement;
  /** The text typed so far. */
  value(): string;
  /** Focus the field with all its text selected. */
  focus(): void;
  /** Release what the field holds (listeners, timers); its element is already out of the page. */
  destroy(): void;
}

/** What a source field is opened with, and what it reports. */
export interface SourceFieldSpec {
  value: string;
  /** Accessible name, e.g. "Math". */
  label: string;
  /** The text is an equation's inside (math syntax), not markup. */
  math: boolean;
  /** The field sits in a line of text (inline math, inline Typst). */
  inline: boolean;
  /** The text changed. */
  onInput(): void;
  /**
   * A key, before the field acts on it. Returns whether the view handled it
   * (commit, cancel, remove); the field then does nothing more with it.
   */
  onKey(event: KeyboardEvent): boolean;
  /** Focus left the field. */
  onBlur(): void;
}

/** Makes source fields; see `SourceFieldHost`. */
export type SourceFieldFactory = (spec: SourceFieldSpec) => SourceField;

/** Options of `SourceFieldHost`. */
export interface SourceFieldHostOptions {
  /**
   * The host's source field, e.g. a code editor with Typst highlighting.
   * `null` (the default) uses a plain textarea.
   */
  create: SourceFieldFactory | null;
}

/** Lets the host supply the field source atoms are edited in (`SourceFieldFactory`). */
export const SourceFieldHost = Extension.create<SourceFieldHostOptions>({
  name: "mycelSourceFieldHost",
  addOptions() {
    return { create: null };
  },
});

function fieldFactoryOf(editor: Editor): SourceFieldFactory {
  const extension = editor.extensionManager.extensions.find((e) => e.name === SourceFieldHost.name);
  return (extension?.options as SourceFieldHostOptions | undefined)?.create ?? textareaField;
}

/** The plain source field: a textarea that grows with its text; Tab indents in a block. */
export function textareaField(spec: SourceFieldSpec): SourceField {
  const field = document.createElement("textarea");
  field.className = "source-field";
  field.value = spec.value;
  field.spellcheck = false;
  field.rows = 1;
  field.setAttribute("aria-label", spec.label);
  field.addEventListener("keydown", (event) => {
    if (spec.onKey(event)) {
      event.preventDefault();
    } else if (event.key === "Tab" && !event.shiftKey && !event.ctrlKey && !event.metaKey && !event.altKey && !spec.inline) {
      // Code indents with Tab (Shift+Tab, or Escape then Tab, still leaves the field).
      event.preventDefault();
      field.setRangeText("  ", field.selectionStart, field.selectionEnd, "end");
      field.dispatchEvent(new Event("input"));
    }
  });
  field.addEventListener("input", () => spec.onInput());
  field.addEventListener("blur", () => spec.onBlur());
  // WebKitGTK and Firefox lack `field-sizing: content`: grow the textarea by hand.
  if (!CSS.supports("field-sizing", "content")) {
    const grow = () => {
      field.style.height = "auto";
      field.style.height = `${field.scrollHeight + 2}px`;
    };
    field.addEventListener("input", grow);
    queueMicrotask(grow);
  }
  return {
    dom: field,
    value: () => field.value,
    focus() {
      field.focus();
      field.select();
    },
    destroy() {},
  };
}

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
  private field: SourceField | undefined;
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
      // A `#table(..)` the table block can hold opens as one; others as source.
      const pos = this.props.getPos();
      const rawTable = this.node.type.name === "rawTypst" && isTableCall(this.source);
      if (rawTable && typeof pos === "number" && !this.field) {
        void openTableAsBlocks(this.props.editor, pos, this.node, this.source).then((opened) => {
          if (!opened) this.open();
        });
        return;
      }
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
    if (source && crops) showRender(this.button, crops);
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
    const field = fieldFactoryOf(this.props.editor)({
      value: this.source,
      label: this.options.label,
      math: this.options.attr === "src",
      inline: this.options.inline,
      onInput: () => {
        if (!this.options.inline) this.scheduleLive();
      },
      onKey: (event) => this.onKey(event),
      onBlur: () => this.close("blur"),
    });
    this.field = field;
    this.original = this.source;
    // The source takes the block's place while it is edited (no second block below the render).
    this.button.hidden = true;
    this.button.tabIndex = -1;
    this.dom.classList.toggle("is-editing", true);
    this.dom.append(field.dom);
    field.focus();
  }

  /** Puts the field's source into the document after a pause, so the block recompiles. */
  private scheduleLive() {
    clearTimeout(this.liveTimer);
    this.liveTimer = setTimeout(() => {
      this.liveTimer = undefined;
      const value = this.field?.value();
      const pos = this.props.getPos();
      if (value === undefined || typeof pos !== "number" || value === this.source) return;
      const { view } = this.props.editor;
      view.dispatch(view.state.tr.setNodeMarkup(pos, undefined, { ...this.node.attrs, [this.options.attr]: value }));
    }, LIVE_DELAY);
  }

  /** The field's keys this view acts on; returns whether it did. */
  private onKey(event: KeyboardEvent): boolean {
    if ((event.key === "Backspace" || event.key === "Delete") && this.field?.value() === "") {
      this.remove(event.key === "Backspace" ? -1 : 1);
      return true;
    }
    if (event.key === "Escape") {
      this.close("cancel");
      return true;
    }
    if (event.key === "Enter" && (event.metaKey || event.ctrlKey || this.options.inline)) {
      // IME: the Enter that confirms a composition must not commit.
      if (event.isComposing || event.keyCode === 229) return false;
      this.close("finish");
      return true;
    }
    return false;
  }

  /** Takes the field out of the page and releases it. Returns its last text. */
  private dropField(): string | undefined {
    const field = this.field;
    if (!field) return undefined;
    clearTimeout(this.liveTimer);
    this.liveTimer = undefined;
    // Cleared first: removing a focused field blurs it, and that blur must find nothing to close.
    this.field = undefined;
    const value = field.value();
    field.dom.remove();
    field.destroy();
    return value;
  }

  /**
   * Backspace or Delete in an empty field: removes the node and puts the
   * caret where the key points (the end of what came before for Backspace,
   * the start of what follows for Delete). A block that was the document's
   * only content leaves an empty paragraph.
   */
  private remove(direction: -1 | 1) {
    if (this.dropField() === undefined) return;
    const { editor } = this.props;
    const pos = this.props.getPos();
    if (typeof pos !== "number") return;
    const tr = editor.state.tr.delete(pos, pos + this.node.nodeSize);
    if (!this.options.inline && tr.doc.content.size === 0) {
      const paragraph = editor.schema.nodes.paragraph?.create();
      if (paragraph) tr.insert(0, paragraph);
    }
    const at = Math.min(pos, tr.doc.content.size);
    tr.setSelection(this.options.inline ? TextSelection.create(tr.doc, at) : Selection.near(tr.doc.resolve(at), direction));
    editor.view.dispatch(tr.scrollIntoView());
    editor.view.focus();
  }

  /**
   * Closes the editor:
   * - `cancel` (Escape) puts the original source back and selects the node;
   * - `finish` (Mod-Enter, inline Enter) commits and moves the caret on: after
   *   an inline node, or into an empty paragraph below a block (reused when
   *   one is there, so it doesn't add lines each time);
   * - `blur` (focus went elsewhere) commits and leaves the selection and
   *   focus where the user put them.
   */
  private close(how: "cancel" | "finish" | "blur") {
    const typed = this.dropField();
    if (typed === undefined) return;
    this.button.hidden = false;
    this.button.tabIndex = 0;
    this.dom.classList.remove("is-editing");

    const { editor } = this.props;
    const pos = this.props.getPos();
    if (typeof pos !== "number") return;
    // Escape undoes the live updates too: back to the source the editor opened with.
    const value = how === "cancel" ? this.original : typed;
    const tr = editor.state.tr;
    if (how !== "cancel" && !value.trim() && this.options.inline) {
      tr.delete(pos, pos + this.node.nodeSize);
      tr.setSelection(TextSelection.create(tr.doc, pos));
    } else {
      if (value !== this.source) tr.setNodeMarkup(pos, undefined, { ...this.node.attrs, [this.options.attr]: value });
      const after = pos + this.node.nodeSize;
      if (how === "cancel") {
        // Back on the node, as before it was opened (Enter opens it again).
        tr.setSelection(NodeSelection.create(tr.doc, pos));
      } else if (how === "finish" && this.options.inline) {
        tr.setSelection(TextSelection.create(tr.doc, after));
      } else if (how === "finish") {
        const next = tr.doc.resolve(after).nodeAfter;
        if (!next?.isTextblock || next.content.size > 0) {
          const paragraph = editor.schema.nodes.paragraph?.create();
          if (paragraph) tr.insert(after, paragraph);
        }
        tr.setSelection(TextSelection.near(tr.doc.resolve(after + 1)));
      }
    }
    if (tr.docChanged || how !== "blur") editor.view.dispatch(tr);
    if (how !== "blur") editor.view.focus();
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
    // While editing, the hidden rendering follows the live updates, so closing shows the latest.
    else if (this.field && cropsChanged && crops && !this.options.inline) {
      showRender(this.button, crops);
      this.button.classList.add("has-render");
    }
    return true;
  }

  selectNode() {
    this.dom.classList.add("ProseMirror-selectednode");
  }

  deselectNode() {
    this.dom.classList.remove("ProseMirror-selectednode");
  }

  /** Keys, clicks and input inside the field belong to it, not to ProseMirror. */
  stopEvent(event: Event): boolean {
    const { target } = event;
    return event.type === OPEN_SOURCE_EDITOR || (target instanceof Node && Boolean(this.field?.dom.contains(target)));
  }

  ignoreMutation(): boolean {
    return true;
  }

  destroy() {
    this.dropField();
  }
}
