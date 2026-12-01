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
function plain(value: string): string {
  return value
    .replace(/\\[`'^"~=.uvHc]\{?([A-Za-z])\}?/g, "$1")
    .replace(/\\&/g, "&")
    .replace(/[{}]/g, "")
    .replace(/\s+/g, " ")
    .trim();
}

/** A person's family name from `Last, First` or `First Last` (a `{Group Name}` stays whole). */
function familyName(person: string): string {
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

/**
 * The entries of a BibTeX file as citation targets, with author–year text
 * (`Westerman et al., 2014`). Not a full BibTeX parser: `@string` macros and
 * concatenation are ignored, which only affects the shown text.
 */
export function parseBibtex(text: string): ReferenceTarget[] {
  const targets: ReferenceTarget[] = [];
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
    entry.lastIndex = Math.max(entry.lastIndex, i);
    const who = authorText(fields.get("author") ?? fields.get("editor") ?? "") || plain(fields.get("organization") ?? fields.get("title") ?? match[2]);
    const year = (fields.get("year") ?? fields.get("date") ?? "").match(/\d{4}/)?.[0] ?? "n.d.";
    const title = plain(fields.get("title") ?? "");
    targets.push({ key: match[2], kind: "citation", text: `${who}, ${year}`, detail: title });
  }
  return targets;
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

function decorate(doc: PmNode, state: Pick<ReferenceState, "citations" | "rendered">): DecorationSet {
  const labels = new Map(documentLabels(doc).map((t) => [t.key, t]));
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
  /** Ctrl/⌘-click on a reference to a label: show the labelled block. */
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
    return [
      new Plugin<ReferenceState>({
        key: referenceKeyPlugin,
        state: {
          init: (_config, state) => {
            const empty = { citations: new Map(), rendered: new Map() };
            return { ...empty, decorations: decorate(state.doc, empty) };
          },
          apply(tr, prev) {
            const meta = tr.getMeta(referenceKeyPlugin) as Partial<ReferenceState> | undefined;
            if (!meta && !tr.docChanged) return prev;
            const next = { citations: meta?.citations ?? prev.citations, rendered: meta?.rendered ?? prev.rendered };
            return { ...next, decorations: decorate(tr.doc, next) };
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
