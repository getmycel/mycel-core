/**
 * Helpers for the front matter shown above the document: the template's
 * arguments as editable fields, and a contents list built from the headings.
 * Pure functions; the host renders the fields and the list.
 */
import type { Node as PmNode } from "@tiptap/pm/model";
import { unwrapContent } from "./content";

/** One heading of the document, for a contents list. */
export interface OutlineEntry {
  level: number;
  text: string;
  /** Child indices from the root, as `revealBlock` takes them. */
  path: number[];
  /** The number Typst gave the heading (`2.1`), when the host knows it. */
  number?: string;
}

/**
 * The document's headings up to `maxLevel`, in order, including headings
 * inside function blocks (an appendix body, for example). Empty headings are
 * left out.
 */
export function documentOutline(doc: PmNode, maxLevel = 3): OutlineEntry[] {
  const entries: OutlineEntry[] = [];
  const walk = (node: PmNode, path: number[]) => {
    node.forEach((child, _offset, index) => {
      const at = [...path, index];
      if (child.type.name === "heading") {
        const level = Number(child.attrs.level ?? 1);
        const text = child.textContent.trim();
        if (level <= maxLevel && text) entries.push({ level, text, path: at });
      } else if (!child.isTextblock && !child.isAtom && child.childCount) {
        walk(child, at);
      }
    });
  };
  walk(doc, []);
  return entries;
}

/** How a template argument's value is edited. */
export type ArgKind = "content" | "string" | "code";

/** Content (`[...]`) gets rich text, a plain string a text field, anything else code. */
export function argKind(value: string): ArgKind {
  if (unwrapContent(value) !== undefined) return "content";
  if (stringValue(value) !== undefined) return "string";
  return "code";
}

/** The text of a Typst string literal, or `undefined` when `code` isn't one. */
export function stringValue(code: string): string | undefined {
  const match = /^"((?:[^"\\]|\\.)*)"$/s.exec(code.trim());
  if (!match) return undefined;
  return match[1].replace(/\\(u\{[0-9a-fA-F]+\}|.)/g, (_, esc: string) => {
    if (esc.startsWith("u{")) return String.fromCodePoint(parseInt(esc.slice(2, -1), 16));
    return ({ n: "\n", t: "\t", r: "\r" } as Record<string, string>)[esc] ?? esc;
  });
}

/** `text` as a Typst string literal. */
export function typstString(text: string): string {
  return `"${text.replace(/\\/g, "\\\\").replace(/"/g, '\\"').replace(/\n/g, "\\n").replace(/\t/g, "\\t")}"`;
}

/** A parameter name as a label: `page-count` → `Page count`. */
export function paramLabel(name: string): string {
  const words = name.replace(/[-_]+/g, " ").trim();
  return words.charAt(0).toUpperCase() + words.slice(1);
}
