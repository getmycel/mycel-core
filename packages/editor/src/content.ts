/**
 * Typst content blocks (`[...]`) as plain markup text, for fields that edit
 * a content value without its brackets (template options).
 */

/**
 * The markup inside `code` when it is one content block (`[My *title*]` →
 * `My *title*`), or `undefined` for any other Typst code (`none`, `"en"`,
 * `[a] + [b]`).
 */
export function unwrapContent(code: string): string | undefined {
  const text = code.trim();
  if (!text.startsWith("[")) return undefined;
  let depth = 0;
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (c === "\\") {
      i++;
      continue;
    }
    if (c === "[") depth++;
    else if (c === "]" && --depth === 0) return i === text.length - 1 ? text.slice(1, -1) : undefined;
  }
  return undefined;
}

/**
 * `markup` as a content block, escaping brackets that don't pair up so the
 * result always parses (`a ] b` → `[a \] b]`).
 */
export function wrapContent(markup: string): string {
  const chars = [...markup];
  const unmatched = new Set<number>();
  const open: number[] = [];
  // A backslash at the very end would escape the closing bracket.
  let dangling = false;
  for (let i = 0; i < chars.length; i++) {
    if (chars[i] === "\\") {
      dangling = i === chars.length - 1;
      i++;
      continue;
    }
    if (chars[i] === "[") open.push(i);
    else if (chars[i] === "]") {
      if (open.length) open.pop();
      else unmatched.add(i);
    }
  }
  for (const i of open) unmatched.add(i);
  const body = chars.map((c, i) => (unmatched.has(i) ? `\\${c}` : c)).join("");
  return `[${body}${dangling ? "\\" : ""}]`;
}

/**
 * The title a template header's `set document(title: ..)` gives (`template`
 * as the doc's `template` attribute), as plain text: a content block's markup
 * without `*`, `_`, `` ` `` and `\`, or a plain string. `undefined` for none
 * or any other code.
 */
export function documentTitle(template: unknown): string | undefined {
  const args = (template as { document?: { args?: { name?: string; value?: string }[] } } | null)?.document?.args;
  const value = args?.find((arg) => arg.name === "title")?.value;
  if (typeof value !== "string") return undefined;
  const plain = /^"([^"\\]*)"$/.exec(value.trim())?.[1];
  const text = (plain ?? unwrapContent(value)?.replace(/[*_`\\]/g, ""))?.trim();
  return text || undefined;
}
