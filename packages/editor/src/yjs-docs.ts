/**
 * Block documents stored in Yjs fragments, read and written without an
 * editor: a page's main document while the editor shows one of its chapters,
 * and chapters converted from Typst text when first opened as blocks.
 */
import { getSchema, type JSONContent } from "@tiptap/core";
import type { Schema } from "@tiptap/pm/model";
import { prosemirrorJSONToYXmlFragment, yXmlFragmentToProsemirror } from "@tiptap/y-tiptap";
import type * as Y from "yjs";
import { mycelExtensions } from "./schema";

let schema: Schema | undefined;

/** The editor's ProseMirror schema, built once. */
export function mycelSchema(): Schema {
  schema ??= getSchema(mycelExtensions({ history: false }));
  return schema;
}

/**
 * The block document in `fragment`, as the editor's `getJSON()` would give
 * it. `attrs` (a page's `OpenPage.attrs`) become the document's attributes;
 * without them the document has none (a chapter).
 */
export function fragmentToJson(fragment: Y.XmlFragment, attrs?: Y.Map<unknown>): JSONContent {
  const json = yXmlFragmentToProsemirror(mycelSchema(), fragment).toJSON() as JSONContent;
  if (attrs) {
    const own: Record<string, unknown> = {};
    for (const [key, value] of attrs) own[key] = value;
    json.attrs = { ...json.attrs, ...own };
  } else {
    delete json.attrs;
  }
  return json;
}

/** Replace `fragment`'s content with block document `json` (in one transaction when integrated). */
export function fillFragment(fragment: Y.XmlFragment, json: JSONContent): void {
  const apply = () => {
    if (fragment.length) fragment.delete(0, fragment.length);
    prosemirrorJSONToYXmlFragment(mycelSchema(), json, fragment);
  };
  if (fragment.doc) fragment.doc.transact(apply);
  else apply();
}
