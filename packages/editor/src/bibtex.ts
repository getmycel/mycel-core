/**
 * Writing BibTeX for sources added in the app: entries from a form or from
 * pasted text (BibTeX, or a DOI resolved by the host), citation keys that
 * don't clash with the page's, and which files the document's
 * `#bibliography(..)` reads.
 */
import type { Node as PmNode } from "@tiptap/pm/model";
import { bibtexEntries, familyName } from "./references";

/** A source as BibTeX fields, before it has a key. */
export interface SourceFields {
  /** Entry type (`article`, `book`, `online`…). */
  type: string;
  /** Field values as plain text, in the order they're written. */
  fields: readonly (readonly [string, string])[];
}

/** Month names and abbreviations (English) as numbers: Typst reads `month = {5}`. */
const MONTHS = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

/** Whether braces in `value` pair up (BibTeX needs them to). */
function balanced(value: string): boolean {
  let depth = 0;
  for (const c of value) {
    if (c === "{") depth++;
    else if (c === "}" && --depth < 0) return false;
  }
  return depth === 0;
}

/** A field value as BibTeX writes it, in braces. */
function braced(name: string, value: string): string {
  let text = value.replace(/\s+/g, " ").trim();
  if (name === "month") {
    const index = MONTHS.indexOf(text.toLowerCase().slice(0, 3));
    if (index >= 0) text = String(index + 1);
  }
  if (!balanced(text)) text = text.replace(/[{}]/g, "");
  return `{${text}}`;
}

/** An entry as BibTeX text, one field per line; empty fields are left out. */
export function formatBibtex(key: string, source: SourceFields): string {
  const fields = source.fields.filter(([, value]) => value.trim());
  const lines = fields.map(([name, value]) => `  ${name} = ${braced(name, value)},`);
  return [`@${source.type}{${key},`, ...lines, "}"].join("\n");
}

/** `key`, or `key` with the first free suffix (`b`, `c`…) when it's taken. */
export function freeKey(key: string, taken: ReadonlySet<string>): string {
  if (!taken.has(key)) return key;
  for (let i = 1; ; i++) {
    // b, c, … z, then ba, bb, …: the bare key counts as the first ("a").
    let suffix = "";
    for (let n = i; n > 0; n = Math.floor(n / 26)) suffix = String.fromCharCode(97 + (n % 26)) + suffix;
    if (!taken.has(key + suffix)) return key + suffix;
  }
}

/** Text as a key part: ASCII letters and digits, lower case. */
function keyPart(text: string): string {
  return text
    .normalize("NFKD")
    .replace(/[\u0300-\u036f]/g, "")
    .toLowerCase()
    .replace(/[^a-z0-9]/g, "");
}

/**
 * A citation key from a source's first author and year (`roussou2019`),
 * else its title's first word; free among `taken`.
 */
export function citationKey(author: string, year: string, title: string, taken: ReadonlySet<string>): string {
  const first = author.split(/\s+and\s+|\n/i).find((name) => name.trim()) ?? "";
  const name = keyPart(first ? familyName(first) : "") || keyPart(title.split(/\s+/).find((w) => keyPart(w).length > 3) ?? "") || "source";
  return freeKey(name + (year.match(/\d{4}/)?.[0] ?? ""), taken);
}

/** One entry of pasted BibTeX: its key and its text. */
export interface PastedEntry {
  key: string;
  type: string;
  /** Field values as written (braces kept), by lower-case name. */
  fields: ReadonlyMap<string, string>;
  text: string;
}

/**
 * The entries in pasted BibTeX, each rewritten one field per line (single-line
 * exports read badly in the file) with a key free among `taken` and the
 * entries before it.
 */
export function pastedEntries(text: string, taken: ReadonlySet<string>): PastedEntry[] {
  const keys = new Set(taken);
  return bibtexEntries(text).map(({ type, key, fields }) => {
    const free = freeKey(key, keys);
    keys.add(free);
    return { key: free, type, fields, text: formatBibtex(free, { type, fields: [...fields] }) };
  });
}

/** A DOI in text (`10.1145/…`, also inside a `doi.org` link), or `undefined`. */
export function findDoi(text: string): string | undefined {
  const match = /\b(10\.\d{4,9}\/[^\s"<>]+)/.exec(text);
  if (!match) return undefined;
  // Trailing punctuation belongs to the sentence, and a closing bracket too unless the DOI opened it.
  let doi = match[1];
  for (;;) {
    const last = doi.at(-1) ?? "";
    const open = { ")": "(", "]": "[" }[last];
    if (".,;:".includes(last) || (open && doi.split(open).length <= doi.split(last).length - 1)) doi = doi.slice(0, -1);
    else return doi;
  }
}

/** Paths in a `bibliography(..)` call's text (`"refs.bib"`, `("a.bib", "b.yml")`), leading `/` or `./` dropped. */
function pathsIn(call: string): string[] {
  return [...call.matchAll(/"([^"\\]+\.(?:bib|ya?ml))"/gi)].map((m) => m[1].replace(/^\.?\//, ""));
}

/**
 * The files the document's bibliography reads: from `#bibliography(..)`
 * blocks, raw Typst calling it, and template arguments that do (a
 * template's `bibliography: bibliography("refs.bib")`). `undefined` when
 * nothing calls it.
 */
export function bibliographyFiles(doc: PmNode): string[] | undefined {
  let found: string[] | undefined;
  const add = (paths: string[]) => (found = [...(found ?? []), ...paths]);
  const template = doc.attrs.template as { args?: { value?: unknown }[] } | null | undefined;
  for (const arg of template?.args ?? []) {
    const value = String(arg.value ?? "");
    if (/\bbibliography\s*\(/.test(value)) add(pathsIn(value));
  }
  doc.descendants((node) => {
    if (node.type.name === "functionBlock" && node.attrs.name === "bibliography") {
      add(pathsIn((node.attrs.args as { value?: unknown }[]).map((a) => String(a.value ?? "")).join(",")));
    } else if (node.type.name === "rawTypst") {
      const source = String(node.attrs.source ?? "");
      if (/#bibliography\s*\(/.test(source)) add(pathsIn(source));
    }
    return !node.isTextblock;
  });
  return found;
}
