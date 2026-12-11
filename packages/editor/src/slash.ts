/**
 * Block menu: typing `#` (Typst's code marker) or `/` in an empty paragraph
 * opens a filterable list of blocks to insert. After `#` the query is a
 * function name, so `(`, `[` or a space closes the menu and leaves the typed
 * text: `#line()` written by hand is converted by `TypstCode` instead. Framework-free: the plugin tracks the query and the
 * highlighted item and handles the keys; the host renders the popup from
 * `onChange` and calls `runSlashItem` when an item is clicked.
 */
import { Extension, type Editor } from "@tiptap/core";
import { Plugin, PluginKey, type EditorState } from "@tiptap/pm/state";

/** One insertable block. */
export interface SlashItem {
  id: string;
  label: string;
  /** Typst-flavoured hint shown next to the label, e.g. `==`. */
  hint: string;
  /** Extra words matched by the filter. */
  keywords: string;
  /** Turns the (now empty) current paragraph into this block. */
  run: (editor: Editor) => void;
}

/** The blocks offered by the menu, in display order. */
export const SLASH_ITEMS: readonly SlashItem[] = [
  { id: "h1", label: "Heading 1", hint: "=", keywords: "h1", run: (e) => e.chain().focus().setHeading({ level: 1 }).run() },
  { id: "h2", label: "Heading 2", hint: "==", keywords: "subtitle h2", run: (e) => e.chain().focus().setHeading({ level: 2 }).run() },
  { id: "h3", label: "Heading 3", hint: "===", keywords: "h3", run: (e) => e.chain().focus().setHeading({ level: 3 }).run() },
  { id: "title", label: "Title", hint: "#title", keywords: "document title", run: (e) => e.chain().focus().setNode("title").run() },
  { id: "bullet", label: "Bulleted list", hint: "-", keywords: "ul unordered", run: (e) => e.chain().focus().toggleBulletList().run() },
  { id: "numbered", label: "Numbered list", hint: "+", keywords: "ol ordered enum", run: (e) => e.chain().focus().toggleOrderedList().run() },
  { id: "task", label: "Task list", hint: "[ ]", keywords: "todo checkbox", run: (e) => e.chain().focus().toggleTaskList().run() },
  { id: "quote", label: "Quote", hint: "#quote", keywords: "blockquote", run: (e) => e.chain().focus().toggleBlockquote().run() },
  { id: "code", label: "Code block", hint: "```", keywords: "raw pre", run: (e) => e.chain().focus().toggleCodeBlock().run() },
  { id: "math", label: "Math", hint: "$ $", keywords: "equation formula", run: (e) => e.chain().focus().insertContent({ type: "mathBlock" }).run() },
  { id: "typst", label: "Typst code", hint: "#", keywords: "raw source function", run: (e) => e.chain().focus().insertContent({ type: "rawTypst" }).run() },
  { id: "divider", label: "Divider", hint: "#divider", keywords: "hr horizontal rule line divider", run: (e) => e.chain().focus().setHorizontalRule().run() },
  {
    id: "table",
    label: "Table",
    hint: "#table",
    keywords: "grid rows columns cells",
    run: (e) =>
      e.chain().focus().insertTable({ rows: 3, cols: 3, withHeaderRow: true }).updateAttributes("table", { columns: 3 }).run(),
  },
];

/** A function call block; an empty `name` opens the call editor right away. */
function functionItem(name: string, hasBody: boolean): SlashItem {
  return {
    id: name ? `fn:${name}` : "function",
    label: name ? `#${name}` : "Function call",
    hint: name ? "used here" : "#f()",
    keywords: name ? "function template" : "function call template package",
    run: (e) =>
      e
        .chain()
        .focus()
        .insertContent({ type: "functionBlock", attrs: { name, hasBody }, content: hasBody ? [{ type: "paragraph" }] : [] })
        .run(),
  };
}

/** A function a package exports, as `@mycel/engine`'s `packageFunctions` lists it. */
export interface PackageFunction {
  name: string;
  docs: string | null;
  params: readonly { kind: "positional" | "named" | "variadic" }[];
}

/** An argument of the template call, with the comments the source has around it. */
export interface TemplateArg {
  name?: string | null;
  value: string;
  /** Comment lines above the argument, verbatim. */
  comments?: string[];
  /** A comment after the argument on its line, with the space before it. */
  note?: string;
}

/** The document's template header (`template` doc attribute). */
export interface TemplateAttr {
  package: string;
  /** Imported names; `["*"]` imports everything. Empty for a module import. */
  items: string[];
  /**
   * For a module import (`#import "@x"` or `#import "@x" as t`), the name it
   * binds; the template and its functions are reached through it (`t.ieee`).
   */
  module?: string;
  /** The template function; for a module import, its path inside the module. */
  name: string;
  args: TemplateArg[];
  /** Comment lines after the last argument, before the closing `)`. */
  argsEnd?: string[];
  /**
   * Setup statements around the import, before the `#show:`, verbatim and in
   * order (`#let`, `#set`, other imports, comments; `""` is a blank line).
   */
  preamble?: string[];
  /** How many `preamble` statements come before the template's import. */
  importAt?: number;
  /**
   * For a closure show rule (`#show: doc => conf(.., doc)`), its parameter
   * and the body's index among `args`.
   */
  closure?: { param: string; at: number };
  /**
   * For a template function that returns the show rule and page functions
   * (`#let (doc, cover, ..) = documentclass(..)` then `#show: doc`): the
   * `#let`'s pattern, the show rule's function (`doc`, or
   * `doc.with(fix-cjk: true)`), and how many `preamble` lines come before
   * the `#let`. `args` are the call's then.
   */
  class?: { pattern: string; show: string; at: number };
}

/**
 * `template` with `name` added to its imports, or `undefined` when it is
 * imported already (by name or by a `*` import).
 */
export function templateWithImport(template: TemplateAttr, name: string): TemplateAttr | undefined {
  // A module import reaches every function already (`t.name`).
  if (template.module) return undefined;
  if (template.items.includes("*") || template.items.includes(name)) return undefined;
  // No items means the header imports just the template function.
  const items = template.items.length ? template.items : [template.name];
  if (items.includes(name)) return undefined;
  return { ...template, items: [...items, name] };
}

/** What a `#show:` rule or a call names to reach the template function: `ieee`, or `t.ieee` through a module. */
export function templateCallee(template: Pick<TemplateAttr, "module" | "name">, name = template.name): string {
  return template.module ? `${template.module}.${name}` : name;
}

/**
 * `template` with new `args`. For a closure show rule, the body keeps its
 * place: after the same positional arguments, or last if it was last.
 */
export function templateWithArgs(template: TemplateAttr, args: TemplateAttr["args"]): TemplateAttr {
  const closure = template.closure;
  if (!closure) return { ...template, args };
  const old = template.args;
  let at = args.length;
  if (closure.at < old.length) {
    let positional = old.slice(0, closure.at).filter((arg) => !arg.name).length;
    at = 0;
    while (positional > 0 && at < args.length) if (!args[at++]?.name) positional--;
  }
  return { ...template, args, closure: { ...closure, at } };
}

/**
 * The header's setup lines (`preamble`) in the places they go: before the
 * template's import, between it and a class's `#let (..) = documentclass(..)`
 * (always empty without a class), and before the `#show:`.
 */
export interface TemplateSetup {
  before: string[];
  between: string[];
  after: string[];
}

/** `template`'s setup lines, split where the import and a class's `#let` go. */
export function templateSetup(template: TemplateAttr): TemplateSetup {
  const preamble = template.preamble ?? [];
  const importAt = Math.min(template.importAt ?? 0, preamble.length);
  const classAt = template.class ? Math.min(Math.max(template.class.at, importAt), preamble.length) : importAt;
  return {
    before: preamble.slice(0, importAt),
    between: preamble.slice(importAt, classAt),
    after: preamble.slice(classAt),
  };
}

/** `template` with new setup lines, the import and a class's `#let` kept between the same parts. */
export function templateWithSetup(template: TemplateAttr, setup: TemplateSetup): TemplateAttr {
  const importAt = setup.before.length;
  const preamble = [...setup.before, ...setup.between, ...setup.after];
  const next: TemplateAttr = { ...template, preamble, importAt };
  if (template.class) next.class = { ...template.class, at: importAt + setup.between.length };
  return next;
}

/**
 * The arguments after the options form saves: `form` holds the value of each
 * parameter it shows (empty when cleared). Arguments it doesn't show stay as
 * they are; the ones it shows keep their place and comments with their new
 * value, or go when cleared; new ones come last, in form order.
 */
export function templateArgsFromForm(args: TemplateArg[], form: [name: string, value: string][]): TemplateArg[] {
  const values = new Map(form);
  const kept = args.flatMap((arg) => {
    if (!arg.name || !values.has(arg.name)) return [arg];
    const value = values.get(arg.name) ?? "";
    values.delete(arg.name);
    if (!value) return [];
    return [value === arg.value ? arg : { ...arg, value }];
  });
  const added = [...values].filter(([, value]) => value).map(([name, value]) => ({ name, value }));
  return [...kept, ...added];
}

/**
 * The template's header rule in short: `#show: ieee.with(..)`,
 * `#show: doc => ieee(..)` for a closure, or `#let (..) = documentclass(..)`
 * for a class.
 */
export function templateShowLabel(template: TemplateAttr): string {
  const callee = templateCallee(template);
  if (template.class) return `#let (..) = ${callee}(..)`;
  return template.closure ? `#show: ${template.closure.param} => ${callee}(..)` : `#show: ${callee}.with(..)`;
}

/**
 * A slash item inserting a call to a template function, e.g. `#theorem[...]`.
 * It also adds the function to the template's import list, so the call
 * compiles; through a module import (`module`), the call is `module.fn`
 * instead. Functions taking positional arguments get a content body.
 */
export function templateFunctionItem(fn: PackageFunction, module?: string): SlashItem {
  const hasBody = fn.params.some((p) => p.kind !== "named");
  const callee = templateCallee({ module, name: fn.name });
  const summary = fn.docs?.split("\n")[0] ?? "";
  return {
    ...functionItem(callee, hasBody),
    hint: "template",
    keywords: `function template ${summary.slice(0, 80)}`,
    run: (e) =>
      e
        .chain()
        .focus()
        .command(({ tr, state }) => {
          const template = state.doc.attrs.template as TemplateAttr | null;
          const updated = template && templateWithImport(template, fn.name);
          if (updated) tr.setDocAttribute("template", updated);
          return true;
        })
        .insertContent({
          type: "functionBlock",
          attrs: { name: callee, hasBody },
          content: hasBody ? [{ type: "paragraph" }] : [],
        })
        .run(),
  };
}

/** A slash command a plugin adds (its `[[tool.mycel.commands]]` entry). */
export interface PluginCommandSpec {
  name: string;
  label: string;
  description: string | null;
  /** The package function the command calls. */
  call: string;
  args: readonly { name: string; type: string; positional: boolean; placeholder: string | null }[];
}

/** A Typst value for a command argument of `type`, starting from its placeholder. */
function argValue(type: string, placeholder: string | null): string {
  switch (type) {
    case "number":
      return placeholder && Number.isFinite(Number(placeholder)) ? placeholder : "0";
    case "bool":
      return placeholder === "true" ? "true" : "false";
    case "content":
      return `[${placeholder ?? ""}]`;
    default:
      return JSON.stringify(placeholder ?? "");
  }
}

/**
 * The Typst a plugin command inserts: the import of its function from the
 * plugin's package and a call with the command's arguments, e.g.
 * `#import "@mycel/github-card:0.1.0": repo-card` then `#repo-card("typst/typst")`.
 */
export function pluginCallSource(spec: string, command: PluginCommandSpec): string {
  const args = command.args.map((a) => (a.positional ? "" : `${a.name}: `) + argValue(a.type, a.placeholder));
  return `#import "${spec}": ${command.call}\n#${command.call}(${args.join(", ")})`;
}

/**
 * A slash item for a plugin command. It inserts a raw Typst block with the
 * import and the call (see `pluginCallSource`), so it renders at once and is
 * edited as source like any rendered call.
 */
export function pluginCommandItem(spec: string, command: PluginCommandSpec): SlashItem {
  return {
    id: `plugin:${spec}:${command.name}`,
    label: command.label,
    hint: "plugin",
    keywords: `plugin ${command.name} ${command.call} ${(command.description ?? "").slice(0, 80)}`,
    run: (e) =>
      e.chain().focus().insertContent({ type: "rawTypst", attrs: { source: pluginCallSource(spec, command) } }).run(),
  };
}

/** Functions already called in the document (e.g. a template's `#slide`), offered for reuse. */
function usedFunctionItems(state: EditorState, limit = 20): SlashItem[] {
  const seen = new Map<string, boolean>();
  state.doc.descendants((node) => {
    if (seen.size >= limit) return false;
    if (node.type.name === "functionBlock" && node.attrs.name && !seen.has(node.attrs.name)) {
      seen.set(String(node.attrs.name), Boolean(node.attrs.hasBody));
    }
    return node.isBlock;
  });
  return [...seen].map(([name, hasBody]) => functionItem(name, hasBody));
}

/** Popup state reported to the host; `undefined` when the menu is closed. */
export interface SlashMenuState {
  query: string;
  items: readonly SlashItem[];
  active: number;
  /** Document range of the `/query` or `#query` text, replaced when an item runs. */
  from: number;
  to: number;
}

interface PluginState {
  open?: SlashMenuState;
  /** Escape closes the menu while the query keeps growing from this text. */
  dismissed?: string;
}

export const slashKey = new PluginKey<PluginState>("mycelSlash");

/** Filters items by label, id and keywords (all query words must match). */
export function filterSlashItems(query: string, items: readonly SlashItem[] = SLASH_ITEMS): SlashItem[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  return items.filter((item) => {
    const haystack = `${item.label} ${item.id} ${item.keywords}`.toLowerCase();
    return words.every((w) => haystack.includes(w));
  });
}

/**
 * `/query` or `#query` of the paragraph holding a collapsed cursor at its
 * end, if any. A `#` query is a Typst identifier; a `/` query may hold spaces.
 */
function slashText(state: EditorState): { text: string; from: number; to: number } | undefined {
  const { selection } = state;
  if (!selection.empty) return undefined;
  const { $from } = selection;
  const parent = $from.parent;
  if (parent.type.name !== "paragraph" || $from.parentOffset !== parent.content.size) return undefined;
  // A table cell holds paragraphs only: none of the blocks fit there.
  if ($from.depth > 1 && $from.node(-1).type.spec.tableRole) return undefined;
  const text = parent.textContent;
  const query = /^\/[^\n/]{0,30}$|^#[\p{L}_][\p{L}\p{N}_-]{0,29}$|^#$/u;
  if (!query.test(text) || parent.childCount > 1) return undefined;
  return { text, from: $from.start(), to: $from.end() };
}

/** Runs an item: removes the `/query` or `#query` text, then inserts the block. */
export function runSlashItem(editor: Editor, item: SlashItem) {
  const open = slashKey.getState(editor.state)?.open;
  if (open) editor.chain().deleteRange({ from: open.from, to: open.to }).run();
  item.run(editor);
}

/** Options of the slash menu extension. */
export interface SlashMenuOptions {
  /** Called whenever the menu opens, closes, filters or moves its highlight. */
  onChange: (state: SlashMenuState | undefined) => void;
  /** DOM id of the host's listbox (for `aria-controls`); items get `${listboxId}-${index}`. */
  listboxId: string;
  /** More items, e.g. the template's functions (`templateFunctionItem`), listed after the built-in blocks. */
  extraItems: () => readonly SlashItem[];
}

/** The slash menu as a Tiptap extension. Add it next to `mycelExtensions()`. */
export const SlashMenu = Extension.create<SlashMenuOptions>({
  name: "mycelSlashMenu",
  addOptions() {
    return { onChange: () => {}, listboxId: "slash-menu", extraItems: () => [] };
  },
  addProseMirrorPlugins() {
    const { editor, options } = this;
    let last: SlashMenuState | undefined;
    return [
      new Plugin<PluginState>({
        key: slashKey,
        state: {
          init: () => ({}),
          apply(tr, prev, _old, state) {
            const meta = tr.getMeta(slashKey) as { move?: number; dismiss?: boolean } | undefined;
            const found = slashText(state);
            if (!found || !editor.isEditable) return {};
            // Typing on after Escape keeps it closed; deleting back past that point reopens it.
            if (meta?.dismiss) return { dismissed: found.text };
            if (prev.dismissed !== undefined && found.text.startsWith(prev.dismissed)) return { dismissed: prev.dismissed };
            const query = found.text.slice(1);
            const extra = options.extraItems();
            const ids = new Set(extra.map((item) => item.id));
            const used = usedFunctionItems(state).filter((item) => !ids.has(item.id));
            const items = filterSlashItems(query, [...SLASH_ITEMS, ...extra, functionItem("", true), ...used]);
            if (!items.length) return {};
            const before = prev.open?.query === query ? prev.open.active : 0;
            const active = (before + (meta?.move ?? 0) + items.length) % items.length;
            return { open: { query, items, active, from: found.from, to: found.to } };
          },
        },
        view: () => ({
          update(view) {
            const open = slashKey.getState(view.state)?.open;
            if (open !== last) {
              last = open;
              options.onChange(open);
            }
          },
          destroy: () => options.onChange(undefined),
        }),
        props: {
          handleKeyDown(view, event) {
            const open = slashKey.getState(view.state)?.open;
            if (!open || event.isComposing) return false;
            const move = { ArrowDown: 1, ArrowUp: -1 }[event.key];
            if (move) {
              view.dispatch(view.state.tr.setMeta(slashKey, { move }));
              return true;
            }
            if (event.key === "Escape") {
              view.dispatch(view.state.tr.setMeta(slashKey, { dismiss: true }));
              return true;
            }
            if (event.key === "Enter" || event.key === "Tab") {
              const item = open.items[open.active];
              if (item) runSlashItem(editor, item);
              return true;
            }
            return false;
          },
          // Combobox semantics on the editable while the menu is open.
          attributes(state): Record<string, string> {
            const open = slashKey.getState(state)?.open;
            if (!open) return {};
            return {
              "aria-expanded": "true",
              "aria-controls": options.listboxId,
              "aria-activedescendant": `${options.listboxId}-${open.active}`,
            };
          },
        },
      }),
    ];
  },
});
