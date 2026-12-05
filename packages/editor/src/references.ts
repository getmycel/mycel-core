/**
 * References in the editor: `@key` (a raw inline node) shows what it points
 * at instead of the bare key: a bibliography entry ("Westerman et al.,
 * 2014") or a labelled heading, figure, table or equation. Unknown keys are
 * marked. The document itself doesn't change: `@key` stays portable Typst.
 *
 * The host loads the page's bibliography (`parseBibtex`) and calls
 * `setCitations`; labels are found in the document as it changes. Node views
 * read what a reference resolves to from a node decoration
 * (`referenceOf`), as block renders do.
 */
import { type Editor, Extension } from "@tiptap/core";
import type { Node as PmNode } from "@tiptap/pm/model";
import { Plugin, PluginKey } from "@tiptap/pm/state";
import { Decoration, DecorationSet, type DecorationSource } from "@tiptap/pm/view";

/** Something `@key` can point at. */
export interface ReferenceTarget {
  key: string;
  kind: "citation" | "heading" | "figure" | "table" | "equation" | "label";
  /** Short text shown in place of the key, e.g. `Westerman et al., 2014` or `Introduction`. */
  text: string;
  /** Longer description for a tooltip, e.g. the cited work's title. */
  detail: string;
  /** Where a label is in the document (child indices from the root). */
  path?: number[];
}

/** A reference as `@key` or `@key[supplement]`, or `undefined`. */
export function referenceKey(source: string): { key: string; supplement: string | null } | undefined {
  const match = /^@([\p{L}\p{N}_][\p{L}\p{N}_:.-]*?)(?:\[(.*)\])?$/su.exec(source.trim());
  if (!match) return undefined;
  return { key: match[1], supplement: match[2] ?? null };
}

// ---- BibTeX ---------------------------------------------------------------------

/** The value of a BibTeX field at `text[at]` (`{…}`, `"…"` or a bare word); returns it and where it ends. */
function bibValue(text: string, at: number): [string, number] {
  let i = at;
  while (/\s/.test(text[i] ?? "")) i++;
  const open = text[i];
  if (open === "{" || open === '"') {
    const close = open === "{" ? "}" : '"';
    let depth = 0;
    const start = i + 1;
    for (i = start; i < text.length; i++) {
      const c = text[i];
      if (c === "\\") i++;
      else if (c === "{") depth++;
      else if (c === "}" && depth > 0) depth--;
      else if (c === close && depth === 0) break;
    }
    return [text.slice(start, i), i + 1];
  }
  const word = /^[^,}\s]*/.exec(text.slice(i))?.[0] ?? "";
  return [word, i + word.length];
}

/** BibTeX text as plain text: braces and simple LaTeX escapes removed. */
export function plain(value: string): string {
  return value
    .replace(/\\[`'^"~=.uvHc]\{?([A-Za-z])\}?/g, "$1")
    .replace(/\\&/g, "&")
    .replace(/[{}]/g, "")
    .replace(/\s+/g, " ")
    .trim();
}

/** A person's family name from `Last, First` or `First Last` (a `{Group Name}` stays whole). */
export function familyName(person: string): string {
  const name = person.trim();
  if (/^\{.*\}$/.test(name)) return plain(name);
  if (name.includes(",")) return plain(name.slice(0, name.indexOf(",")));
  const words = plain(name).split(" ");
  return words[words.length - 1] ?? "";
}

/** "A", "A & B" or "A et al." from a BibTeX author list. */
function authorText(authors: string): string {
  const names = authors
    .split(/\s+and\s+/i)
    .map(familyName)
    .filter(Boolean);
  if (names.length >= 3) return `${names[0]} et al.`;
  return names.join(" & ");
}

/** One BibTeX entry as read from a file. */
export interface BibtexEntry {
  /** Entry type, lower case (`article`). */
  type: string;
  key: string;
  /** Field values by lower-case name, as written (braces and escapes kept). */
  fields: Map<string, string>;
  /** Where the entry starts (`@`) and ends (after its closing brace) in the text. */
  start: number;
  end: number;
}

/**
 * The entries of BibTeX text with their raw field values. Not a full BibTeX
 * parser: `@string`, `@comment` and `@preamble` are skipped, and macros and
 * concatenation aren't resolved.
 */
export function bibtexEntries(text: string): BibtexEntry[] {
  const entries: BibtexEntry[] = [];
  const entry = /@([A-Za-z]+)\s*[{(]\s*([^,\s]+)\s*,/g;
  for (let match = entry.exec(text); match; match = entry.exec(text)) {
    const type = match[1].toLowerCase();
    if (type === "string" || type === "comment" || type === "preamble") continue;
    const fields = new Map<string, string>();
    let i = entry.lastIndex;
    for (;;) {
      const field = /^\s*([A-Za-z][\w-]*)\s*=/.exec(text.slice(i, i + 200));
      if (!field) break;
      const [value, end] = bibValue(text, i + field[0].length);
      fields.set(field[1].toLowerCase(), value);
      i = end;
      const comma = /^\s*,/.exec(text.slice(i));
      if (!comma) break;
      i += comma[0].length;
    }
    const close = /^\s*[})]/.exec(text.slice(i));
    if (close) i += close[0].length;
    entry.lastIndex = Math.max(entry.lastIndex, i);
    entries.push({ type, key: match[2], fields, start: match.index, end: i });
  }
  return entries;
}

/**
 * The entries of a BibTeX file as citation targets, with author–year text
 * (`Westerman et al., 2014`). `@string` macros and concatenation are
 * ignored, which only affects the shown text.
 */
export function parseBibtex(text: string): ReferenceTarget[] {
  return bibtexEntries(text).map(({ key, fields }) => {
    const who = authorText(fields.get("author") ?? fields.get("editor") ?? "") || plain(fields.get("organization") ?? fields.get("title") ?? key);
    const year = (fields.get("year") ?? fields.get("date") ?? "").match(/\d{4}/)?.[0] ?? "n.d.";
    const title = plain(fields.get("title") ?? "");
    return { key, kind: "citation", text: `${who}, ${year}`, detail: title };
  });
}

// ---- Labels -----------------------------------------------------------------------

const LABEL = /<([\p{L}\p{N}_][\p{L}\p{N}_:.-]*)>\s*$/u;

/** What a labelled figure holds, from its call: `table(` makes it a table. */
function figureKind(source: string): "figure" | "table" {
  return /\btable\s*\(/.test(source) ? "table" : "figure";
}

/** A figure call's caption text, if it has a simple one. */
function caption(source: string): string {
  return /caption:\s*\[([^\]]*)\]/.exec(source)?.[1]?.trim() ?? "";
}

/**
 * The labels in the document as reference targets: block `label` attributes
 * (headings, math), raw blocks ending in `<label>`, and an inline `<label>`
 * after a figure call in the same paragraph.
 */
export function documentLabels(doc: PmNode): ReferenceTarget[] {
  const targets: ReferenceTarget[] = [];
  const walk = (node: PmNode, path: number[]) => {
    node.forEach((child, _offset, index) => {
      const at = [...path, index];
      const label = typeof child.attrs.label === "string" ? LABEL.exec(child.attrs.label)?.[1] : undefined;
      if (label) {
        let kind: ReferenceTarget["kind"] = "label";
        let text = label;
        if (child.type.name === "heading") [kind, text] = ["heading", child.textContent.trim()];
        else if (child.type.name === "mathBlock") [kind, text] = ["equation", "Equation"];
        else if (child.type.name === "functionBlock" && child.attrs.name === "figure") {
          // `#figure(table(..), caption: [..]) <label>`: the call's source, rebuilt from its arguments.
          const args = Array.isArray(child.attrs.args) ? (child.attrs.args as { name?: string | null; value: string }[]) : [];
          const call = `#figure(${args.map((a) => (a.name ? `${a.name}: ${a.value}` : a.value)).join(", ")})`;
          [kind, text] = [figureKind(call), caption(call) || label];
        }
        targets.push({ key: label, kind, text: text || label, detail: `<${label}>`, path: at });
      }
      if (child.type.name === "rawTypst") {
        const source = String(child.attrs.source ?? "");
        const found = LABEL.exec(source)?.[1];
        if (found) {
          const kind = /#figure\s*\(/.test(source) ? figureKind(source) : "label";
          targets.push({ key: found, kind, text: caption(source) || found, detail: `<${found}>`, path: at });
        }
      } else if (child.isTextblock) {
        // `#figure(…) <label>` written inline: the label follows the figure.
        let previous = "";
        child.forEach((inline) => {
          const source = inline.type.name === "rawInline" ? String(inline.attrs.source ?? "") : "";
          const found = /^<([\p{L}\p{N}_][\p{L}\p{N}_:.-]*)>$/u.exec(source.trim())?.[1];
          if (found) {
            const kind = /#figure\s*\(/.test(previous) ? figureKind(previous) : "label";
            targets.push({ key: found, kind, text: caption(previous) || found, detail: `<${found}>`, path: at });
          }
          if (inline.type.name === "rawInline") previous = source;
          else if (!inline.isText || inline.text?.trim()) previous = "";
        });
      } else if (child.childCount && !child.isAtom) {
        walk(child, at);
      }
    });
  };
  walk(doc, []);
  return targets;
}

// ---- The plugin --------------------------------------------------------------------

/** What a reference node resolved to, carried in its decoration. */
export interface ResolvedReference {
  key: string;
  supplement: string | null;
  /** `undefined` when nothing has that key. */
  target: ReferenceTarget | undefined;
  /** The text Typst printed for it in the last compile (style and numbering applied). */
  rendered?: string;
}

/** A reference as Typst printed it: the `index`-th reference in the textblock at `path`. */
export interface RenderedReference {
  path: readonly number[];
  index: number;
  text: string;
}

interface ReferenceState {
  citations: ReadonlyMap<string, ReferenceTarget>;
  /** Printed texts by `path#index` (see `renderedKey`). */
  rendered: ReadonlyMap<string, string>;
  decorations: DecorationSet;
}

const renderedKey = (path: readonly number[], index: number) => `${path.join(".")}#${index}`;

const referenceKeyPlugin = new PluginKey<ReferenceState>("mycelReferences");

/** Spec key of the decorations carrying a reference's target. */
const SPEC = "mycelReference";

/** Where a reference is used: its textblock, with text around it to tell uses apart. */
export interface ReferenceUse {
  /** The textblock holding the reference (child indices from the root). */
  path: number[];
  /** Index among the textblock's references (as in `RenderedReference`). */
  index: number;
  /** The nearest heading before it, if any. */
  section: string;
  /** Text just before the reference, e.g. `…as shown in`. */
  before: string;
}

/** Every `@key` reference in `doc`, by key, in document order. */
export function referenceUses(doc: PmNode): Map<string, ReferenceUse[]> {
  const uses = new Map<string, ReferenceUse[]>();
  let section = "";
  const walk = (node: PmNode, path: number[]) => {
    let index = 0;
    node.forEach((child, offset, i) => {
      if (child.type.name === "heading") section = child.textContent.trim();
      if (child.type.name === "rawInline") {
        const ref = referenceKey(String(child.attrs.source ?? ""));
        if (!ref) return;
        // Other references and inline Typst before it read as their source (`@intro`), not as nothing.
        const leaf = (n: PmNode) => (n.type.name === "rawInline" ? String(n.attrs.source ?? "") : " ");
        const before = node.textBetween(Math.max(0, offset - 60), offset, " ", leaf).replace(/\s+/g, " ").trimStart();
        const use = { path, index: index++, section, before: offset > 60 ? `…${before}` : before };
        uses.set(ref.key, [...(uses.get(ref.key) ?? []), use]);
      } else if (!child.isText && !child.isAtom) {
        walk(child, [...path, i]);
      }
    });
  };
  walk(doc, []);
  return uses;
}

/** The node at `path` (child indices from the root) and its position. */
function nodeAt(doc: PmNode, path: readonly number[]): { node: PmNode; pos: number } | undefined {
  let node = doc;
  let pos = -1;
  for (const index of path) {
    if (index >= node.childCount) return undefined;
    pos += 1;
    for (let i = 0; i < index; i++) pos += node.child(i).nodeSize;
    node = node.child(index);
  }
  return pos < 0 ? undefined : { node, pos };
}

/** Whether a block is the document's bibliography (`#bibliography(..)`). */
function isBibliography(node: PmNode): boolean {
  if (node.type.name === "functionBlock") return node.attrs.name === "bibliography";
  if (node.type.name === "rawTypst") return /#bibliography\s*\(/.test(String(node.attrs.source ?? ""));
  return false;
}

/** One use as a button that jumps to it. */
function useButton(use: ReferenceUse, label: string, onJump: (path: number[]) => void): HTMLButtonElement {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "backlink";
  button.textContent = label;
  button.title = [use.section && `§ ${use.section}`, use.before && `${use.before} @…`].filter(Boolean).join("\n");
  button.addEventListener("click", () => onJump(use.path));
  return button;
}

/** A use's label in a list: its section and the text before it. */
function useLabel(use: ReferenceUse): string {
  const where = use.section ? `§ ${use.section}` : "";
  const text = use.before ? `${use.before}` : "";
  return [where, text].filter(Boolean).join(" — ") || "Reference";
}

/** `<details>` listing where a label is referenced. */
function labelBacklinks(uses: readonly ReferenceUse[], onJump: (path: number[]) => void): HTMLElement {
  const details = document.createElement("details");
  details.className = "backlinks";
  details.dataset.backlinks = "label";
  details.contentEditable = "false";
  const summary = document.createElement("summary");
  summary.textContent = uses.length === 1 ? "Referenced once" : `Referenced ${uses.length} times`;
  const list = document.createElement("ul");
  for (const use of uses) {
    const item = document.createElement("li");
    item.append(useButton(use, useLabel(use), onJump));
    list.append(item);
  }
  details.append(summary, list);
  return details;
}

/** `<details>` listing each bibliography entry and where it is cited (uncited ones last). */
function bibliographyBacklinks(
  citations: ReadonlyMap<string, ReferenceTarget>,
  uses: ReadonlyMap<string, readonly ReferenceUse[]>,
  onJump: (path: number[]) => void,
): HTMLElement {
  const details = document.createElement("details");
  details.className = "backlinks";
  details.dataset.backlinks = "bibliography";
  details.contentEditable = "false";
  const cited = [...uses.keys()].filter((key) => citations.has(key));
  const uncited = [...citations.keys()].filter((key) => !uses.has(key));
  const summary = document.createElement("summary");
  summary.textContent = `${cited.length} of ${citations.size} ${citations.size === 1 ? "source" : "sources"} cited`;
  const list = document.createElement("ul");
  for (const key of [...cited, ...uncited]) {
    const target = citations.get(key);
    if (!target) continue;
    const item = document.createElement("li");
    item.dataset.key = key;
    const name = document.createElement("span");
    name.className = "backlink-entry";
    name.textContent = target.text;
    name.title = [target.detail, `@${key}`].filter(Boolean).join("\n");
    item.append(name);
    const found = uses.get(key) ?? [];
    if (!found.length) {
      const none = document.createElement("span");
      none.className = "backlink-none";
      none.textContent = "not cited";
      item.append(none);
    }
    // Several uses in one section are told apart by number: "Method", "Method (2)".
    const perSection = new Map<string, number>();
    for (const use of found) {
      const n = (perSection.get(use.section) ?? 0) + 1;
      perSection.set(use.section, n);
      const label = use.section || "Before any heading";
      item.append(useButton(use, n > 1 ? `${label} (${n})` : label, onJump));
    }
    list.append(item);
  }
  details.append(summary, list);
  return details;
}

/** A widget showing backlinks at the end of a textblock, or right after another block. */
function backlinksWidget(node: PmNode, pos: number, key: string, toDom: () => HTMLElement): Decoration {
  const at = node.isTextblock ? pos + node.nodeSize - 1 : pos + node.nodeSize;
  return Decoration.widget(at, toDom, {
    key,
    side: node.isTextblock ? 1 : -1,
    ignoreSelection: true,
    stopEvent: () => true,
  });
}

function decorate(
  doc: PmNode,
  state: Pick<ReferenceState, "citations" | "rendered">,
  onJump: (path: number[]) => void,
): DecorationSet {
  const labelList = documentLabels(doc);
  const labels = new Map(labelList.map((t) => [t.key, t]));
  const decorations: Decoration[] = [];
  // Paths and per-textblock indexes, to match what the host reported.
  const walk = (node: PmNode, pos: number, path: number[]) => {
    let index = 0;
    node.forEach((child, offset, i) => {
      const at = pos + offset;
      if (child.type.name === "rawInline") {
        const ref = referenceKey(String(child.attrs.source ?? ""));
        if (!ref) return;
        const target = labels.get(ref.key) ?? state.citations.get(ref.key);
        const rendered = state.rendered.get(renderedKey(path, index++)) || undefined;
        const resolved: ResolvedReference = { ...ref, target, rendered };
        decorations.push(Decoration.node(at, at + child.nodeSize, {}, { [SPEC]: resolved }));
      } else if (!child.isText && !child.isAtom) {
        walk(child, at + 1, [...path, i]);
      }
    });
  };
  walk(doc, 0, []);

  // Backlinks: on each referenced label, where it is referenced; on the bibliography, where each entry is cited.
  const uses = referenceUses(doc);
  const shown = new Set<string>();
  for (const target of labelList) {
    const found = uses.get(target.key);
    if (!found || !target.path || shown.has(target.path.join("."))) continue;
    const block = nodeAt(doc, target.path);
    if (!block) continue;
    shown.add(target.path.join("."));
    const key = `backlinks:${target.key}:${JSON.stringify(found)}`;
    decorations.push(backlinksWidget(block.node, block.pos, key, () => labelBacklinks(found, onJump)));
  }
  if (state.citations.size) {
    doc.descendants((node, pos) => {
      if (!isBibliography(node)) return !node.isTextblock;
      const cited = new Map([...uses].filter(([key]) => state.citations.has(key)));
      const key = `bibliography:${[...state.citations.keys()].join(",")}:${JSON.stringify([...cited])}`;
      decorations.push(backlinksWidget(node, pos, key, () => bibliographyBacklinks(state.citations, cited, onJump)));
      return false;
    });
  }
  return DecorationSet.create(doc, decorations);
}

/** Replace the bibliography entries references can point at. */
export function setCitations(editor: Editor, citations: readonly ReferenceTarget[]): void {
  if (editor.isDestroyed) return;
  const meta: Partial<ReferenceState> = { citations: new Map(citations.map((t) => [t.key, t])) };
  editor.view.dispatch(editor.state.tr.setMeta(referenceKeyPlugin, meta).setMeta("addToHistory", false));
}

/** Replace the printed texts of references, after a compile. */
export function setRenderedReferences(editor: Editor, references: readonly RenderedReference[]): void {
  if (editor.isDestroyed) return;
  const meta: Partial<ReferenceState> = { rendered: new Map(references.map((r) => [renderedKey(r.path, r.index), r.text])) };
  editor.view.dispatch(editor.state.tr.setMeta(referenceKeyPlugin, meta).setMeta("addToHistory", false));
}

/** Every reference target: the document's labels and the bibliography entries. */
export function referenceTargets(editor: Editor): ReferenceTarget[] {
  const citations = referenceKeyPlugin.getState(editor.state)?.citations ?? new Map();
  return [...documentLabels(editor.state.doc), ...citations.values()];
}

/** What a node view's decorations say its reference points at, if it is one. */
export function referenceOf(decorations: readonly Decoration[] | DecorationSource | undefined): ResolvedReference | undefined {
  if (!Array.isArray(decorations)) return undefined;
  for (const decoration of decorations as readonly Decoration[]) {
    const found = (decoration.spec as Record<string, unknown> | undefined)?.[SPEC];
    if (found) return found as ResolvedReference;
  }
  return undefined;
}

/**
 * The text a reference chip shows: what Typst printed in the last compile
 * (`(Westerman et al. 2014)`, `Table 1`), else a guess from the target
 * (`Westerman et al., 2014, p. 4`).
 */
export function referenceText(ref: ResolvedReference): string {
  if (ref.rendered) return ref.rendered;
  const base = ref.target?.text ?? `@${ref.key}`;
  return ref.supplement ? `${base}, ${ref.supplement}` : base;
}

/** Options of `References`. */
export interface ReferencesOptions {
  /**
   * Show the block at `path`: Ctrl/⌘-click on a reference to a label, or a
   * click on one of the places a label or source is referenced (the
   * backlinks listed on labelled blocks and the bibliography).
   */
  onJump: (path: number[]) => void;
}

/** Resolves `@key` references in the document (see the module docs). */
export const References = Extension.create<ReferencesOptions>({
  name: "mycelReferences",
  addOptions() {
    return { onJump: () => {} };
  },
  addProseMirrorPlugins() {
    const { options } = this;
    const jump = (path: number[]) => options.onJump(path);
    return [
      new Plugin<ReferenceState>({
        key: referenceKeyPlugin,
        state: {
          init: (_config, state) => {
            const empty = { citations: new Map(), rendered: new Map() };
            return { ...empty, decorations: decorate(state.doc, empty, jump) };
          },
          apply(tr, prev) {
            const meta = tr.getMeta(referenceKeyPlugin) as Partial<ReferenceState> | undefined;
            if (!meta && !tr.docChanged) return prev;
            const next = { citations: meta?.citations ?? prev.citations, rendered: meta?.rendered ?? prev.rendered };
            return { ...next, decorations: decorate(tr.doc, next, jump) };
          },
        },
        props: {
          decorations: (state) => referenceKeyPlugin.getState(state)?.decorations,
          handleClickOn(view, _pos, node, nodePos, event) {
            if (node.type.name !== "rawInline" || !(event.ctrlKey || event.metaKey)) return false;
            const found = referenceKeyPlugin
              .getState(view.state)
              ?.decorations.find(nodePos, nodePos + node.nodeSize)
              .map((d) => (d.spec as Record<string, unknown>)[SPEC] as ResolvedReference | undefined)
              .find(Boolean);
            const path = found?.target?.path;
            if (!path) return false;
            options.onJump(path);
            return true;
          },
        },
      }),
    ];
  },
});
