/**
 * Raw Typst blocks that draw nothing get a reader-friendly display instead
 * of their source: comments read as notes, imports as a short "uses …"
 * line. The source is unchanged and still opens for editing.
 */

/** How a raw Typst block displays when it has no rendering. */
export interface RawDisplay {
  /** A one-line comment reads as a quiet aside; a longer one (`note`) as a note. */
  kind: "comment" | "note" | "import";
  /** The text shown in place of the source. */
  text: string;
}

/** A line that is only decoration: rules of `═`, `─`, `=`, `-`, `*` and the like. */
const RULE = /^[\s═─━=\-*_#~·•]+$/u;

/** The text of a source made only of comments, or `undefined`. */
function commentText(source: string): string | undefined {
  const trimmed = source.trim();
  if (!trimmed) return undefined;
  let lines: string[];
  if (trimmed.startsWith("/*") && trimmed.endsWith("*/") && trimmed.indexOf("*/") === trimmed.length - 2) {
    lines = trimmed
      .slice(2, -2)
      .split("\n")
      .map((line) => line.replace(/^\s*\*?\s?/, ""));
  } else {
    const raw = trimmed.split("\n").map((line) => line.trim());
    if (!raw.every((line) => !line || line.startsWith("//"))) return undefined;
    lines = raw.map((line) => line.replace(/^\/\/+\s?/, ""));
  }
  const text = lines
    .filter((line) => !RULE.test(line))
    .join("\n")
    .trim();
  return text || undefined;
}

/**
 * A package spec or file as a reader would name it: Universe packages by
 * name (`@preview/cetz:0.4.0` → `cetz 0.4.0`), others with their namespace
 * (`@mycel/sdk 0.1.0`).
 */
function sourceName(spec: string): string {
  const pkg = /^@([^/]+)\/([^:]+):(.+)$/.exec(spec);
  if (!pkg) return spec;
  const [, namespace, name, version] = pkg;
  return namespace === "preview" ? `${name} ${version}` : `@${namespace}/${name} ${version}`;
}

/** The "uses …" text of a source made only of `#import` lines, or `undefined`. */
function importText(source: string): string | undefined {
  const lines = source
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean);
  if (!lines.length) return undefined;
  const parts: string[] = [];
  for (const line of lines) {
    const found = /^#import\s+"([^"]+)"(?:\s+as\s+([\w-]+))?\s*(?::\s*(.+?))?\s*$/.exec(line);
    if (!found) return undefined;
    const [, spec, alias, items] = found;
    const from = sourceName(spec);
    if (items?.trim() === "*") parts.push(`everything from ${from}`);
    else if (items) parts.push(`${items.replace(/\s+/g, " ")} from ${from}`);
    else parts.push(alias ? `${from} as ${alias}` : from);
  }
  return `Uses ${parts.join("; ")}`;
}

/** How `source` displays when it draws nothing, or `undefined` to show it as code. */
export function rawDisplay(source: string): RawDisplay | undefined {
  const comment = commentText(source);
  if (comment !== undefined) return { kind: comment.includes("\n") ? "note" : "comment", text: comment };
  const imports = importText(source);
  if (imports !== undefined) return { kind: "import", text: imports };
  return undefined;
}
