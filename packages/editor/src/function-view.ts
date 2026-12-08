/**
 * Node view for `functionBlock`: a header showing the call (`#name(args)`),
 * and the editable body below. A call without a body shows its rendering in
 * the header once the host has one (see `BlockRenders`); clicking it edits
 * the call as Typst source: the block becomes a raw Typst block holding the
 * call (laid out one argument per line when it is long) with its source
 * editor open, so any formatting the user types is kept as written. A call
 * with a body opens a small form for its name and arguments instead, since
 * the body is edited in place. Framework-free DOM.
 */
import type { NodeViewRenderer, NodeViewRendererProps } from "@tiptap/core";
import type { Node as PmNode } from "@tiptap/pm/model";
import { NodeSelection } from "@tiptap/pm/state";
import type { Decoration } from "@tiptap/pm/view";
import { type RenderCrop, blockRenderOf, cropsKey, showRender } from "./block-render";
import { OPEN_SOURCE_EDITOR } from "./source-view";
import { openTableAsBlocks } from "./table";

/** One argument; `name` is `null` for a positional argument. `value` is Typst code. */
export interface FunctionArg {
  name: string | null;
  value: string;
}

/** Typst identifiers (`-` allowed after the first char), dotted for paths like `page-args.insert`. */
const FUNCTION_NAME = "[A-Za-z_][A-Za-z0-9_\\-]*(\\.[A-Za-z_][A-Za-z0-9_\\-]*)*";
const ARG_NAME = "[A-Za-z_][A-Za-z0-9_\\-]*";

/** Typst call syntax for the header, e.g. `#figure(caption: [..])`. */
export function formatCall(name: string, args: readonly FunctionArg[]): string {
  const list = args.map((a) => (a.name ? `${a.name}: ${a.value}` : a.value)).join(", ");
  return `#${name || "…"}${args.length ? `(${list})` : ""}`;
}

/** A call longer than this (or with a multi-line argument) puts each argument on its own line. */
const ONE_LINE = 72;

/**
 * Typst source for a call, written to be edited: one line when short,
 * otherwise one argument per line with a trailing comma, as Typst code is
 * usually formatted.
 */
export function callSource(name: string, args: readonly FunctionArg[]): string {
  const call = formatCall(name, args);
  if (call.length <= ONE_LINE && !call.includes("\n")) return call;
  const lines = args.map((a) => `  ${(a.name ? `${a.name}: ${a.value}` : a.value).replace(/\n/g, "\n  ")},`);
  return `#${name}(\n${lines.join("\n")}\n)`;
}

/** Builds the `functionBlock` node view renderer. */
export function functionNodeView(): NodeViewRenderer {
  return (props) => new FunctionView(props);
}

class FunctionView {
  readonly dom: HTMLElement;
  readonly contentDOM: HTMLElement;
  private readonly header: HTMLElement;
  private readonly button: HTMLButtonElement;
  private form: HTMLFormElement | undefined;
  private node: PmNode;
  /** The call's area of the page render, when the host has one. */
  private crops: readonly RenderCrop[] | undefined;

  constructor(private readonly props: NodeViewRendererProps) {
    this.node = props.node;
    this.crops = blockRenderOf(props.decorations);
    this.dom = document.createElement("section");
    this.header = document.createElement("div");
    this.header.className = "function-header";
    this.header.contentEditable = "false";
    this.button = document.createElement("button");
    this.button.type = "button";
    this.button.className = "function-call";
    this.button.addEventListener("click", () => this.open());
    this.header.append(this.button);
    this.contentDOM = document.createElement("div");
    this.contentDOM.className = "function-body";
    this.dom.append(this.header, this.contentDOM);
    this.render();
    if (!this.node.attrs.name && props.editor.isFocused) queueMicrotask(() => this.open());
  }

  private get args(): FunctionArg[] {
    return Array.isArray(this.node.attrs.args) ? (this.node.attrs.args as FunctionArg[]) : [];
  }

  private render() {
    const name = String(this.node.attrs.name ?? "");
    this.dom.dataset.functionBlock = name;
    // A body is edited in place, so only body-less calls show their rendering.
    const crops = this.node.attrs.hasBody ? undefined : this.crops;
    if (crops) showRender(this.button, crops);
    else this.button.textContent = formatCall(name, this.args);
    this.button.classList.toggle("has-render", Boolean(crops));
    this.button.title = crops ? formatCall(name, this.args) : "";
    this.button.setAttribute(
      "aria-label",
      this.editsAsSource ? `Function ${name || "unnamed"}, edit as Typst` : `Function ${name || "unnamed"}, edit arguments`,
    );
    this.contentDOM.hidden = !this.node.attrs.hasBody && this.node.childCount === 0;
  }

  /** A named call without a body is edited as Typst source (see the file comment). */
  private get editsAsSource(): boolean {
    return Boolean(this.node.attrs.name) && !this.node.attrs.hasBody && this.node.childCount === 0;
  }

  /** Replaces the call with a raw Typst block holding its source, and opens that block's editor. */
  private editAsSource(): boolean {
    const { editor } = this.props;
    const raw = editor.schema.nodes.rawTypst;
    const pos = this.props.getPos();
    if (!raw || typeof pos !== "number") return false;
    const { id, tight, label } = this.node.attrs as Record<string, unknown>;
    const node = raw.create({ id, tight, label, source: callSource(String(this.node.attrs.name), this.args) });
    const tr = editor.state.tr.replaceWith(pos, pos + this.node.nodeSize, node);
    tr.setSelection(NodeSelection.create(tr.doc, pos));
    editor.view.dispatch(tr);
    // The new node's view exists after the dispatch; ask it to open its editor.
    editor.view.nodeDOM(pos)?.dispatchEvent(new CustomEvent(OPEN_SOURCE_EDITOR));
    return true;
  }

  private open() {
    if (this.form || !this.props.editor.isEditable) return;
    if (this.editsAsSource && this.node.attrs.name === "table") {
      // A table the table block can hold opens as one; any other stays source.
      const pos = this.props.getPos();
      const source = callSource("table", this.args);
      if (typeof pos === "number") {
        void openTableAsBlocks(this.props.editor, pos, this.node, source).then((opened) => {
          if (!opened) this.editAsSource();
        });
        return;
      }
    }
    if (this.editsAsSource && this.editAsSource()) return;
    const form = document.createElement("form");
    form.className = "function-form";
    form.setAttribute("aria-label", "Function call");
    const nameInput = input("Function name", String(this.node.attrs.name ?? ""), FUNCTION_NAME, true);
    nameInput.className = "function-name";
    const rows = document.createElement("ol");
    rows.className = "function-args";
    const addRow = (arg: FunctionArg) => rows.append(argRow(arg, rows));
    for (const arg of this.args) addRow(arg);

    const add = button("Add argument", () => {
      addRow({ name: null, value: "" });
      rows.lastElementChild?.querySelector("input")?.focus();
    });
    const done = document.createElement("button");
    done.type = "submit";
    done.textContent = "Done";
    const cancel = button("Cancel", () => this.close());
    const actions = document.createElement("div");
    actions.className = "function-actions";
    actions.append(add, cancel, done);
    form.append(nameInput, rows, actions);

    form.addEventListener("submit", (event) => {
      event.preventDefault();
      this.commit(nameInput.value.trim(), readArgs(rows));
    });
    form.addEventListener("keydown", (event) => {
      if (event.key === "Escape") {
        event.preventDefault();
        this.close();
      }
    });
    this.form = form;
    this.button.hidden = true;
    this.header.append(form);
    nameInput.focus();
  }

  private commit(name: string, args: FunctionArg[]) {
    const pos = this.props.getPos();
    this.close();
    if (typeof pos !== "number") return;
    const { view } = this.props.editor;
    view.dispatch(view.state.tr.setNodeMarkup(pos, undefined, { ...this.node.attrs, name, args }));
    view.focus();
  }

  private close() {
    this.form?.remove();
    this.form = undefined;
    this.button.hidden = false;
    this.render();
  }

  update(node: PmNode, decorations: readonly Decoration[]): boolean {
    if (node.type !== this.node.type) return false;
    const crops = blockRenderOf(decorations);
    const changed = node !== this.node || cropsKey(crops) !== cropsKey(this.crops);
    this.node = node;
    this.crops = crops;
    if (!this.form && changed) this.render();
    return true;
  }

  /** The header (form, buttons) handles its own events. */
  stopEvent(event: Event): boolean {
    return event.target instanceof Node && this.header.contains(event.target);
  }

  /** Only the body is ProseMirror's; header changes are ours. */
  ignoreMutation(mutation: MutationRecord | { type: "selection"; target: Node }): boolean {
    if (mutation.type === "selection") return false;
    return !this.contentDOM.contains(mutation.target);
  }
}

function input(label: string, value: string, pattern?: string, required = false): HTMLInputElement {
  const el = document.createElement("input");
  el.type = "text";
  el.value = value;
  el.spellcheck = false;
  el.autocomplete = "off";
  el.setAttribute("aria-label", label);
  if (pattern) el.pattern = pattern;
  el.required = required;
  return el;
}

function button(label: string, onClick: () => void): HTMLButtonElement {
  const el = document.createElement("button");
  el.type = "button";
  el.textContent = label;
  el.addEventListener("click", onClick);
  return el;
}

function argRow(arg: FunctionArg, rows: HTMLElement): HTMLLIElement {
  const li = document.createElement("li");
  const n = rows.children.length + 1;
  const name = input(`Argument ${n} name (empty for positional)`, arg.name ?? "", ARG_NAME);
  name.placeholder = "name";
  name.className = "arg-name";
  const value = input(`Argument ${n} value (Typst code)`, arg.value, undefined, true);
  value.placeholder = "value";
  value.className = "arg-value";
  const remove = button("Remove", () => li.remove());
  remove.setAttribute("aria-label", `Remove argument ${n}`);
  li.append(name, value, remove);
  return li;
}

function readArgs(rows: HTMLElement): FunctionArg[] {
  return [...rows.querySelectorAll("li")].map((li) => {
    const name = li.querySelector<HTMLInputElement>(".arg-name")?.value.trim() ?? "";
    const value = li.querySelector<HTMLInputElement>(".arg-value")?.value.trim() ?? "";
    return { name: name || null, value };
  });
}
