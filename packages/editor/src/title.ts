/**
 * Typst 0.15's title block: `#title[..]` with its own text, or `#title()`,
 * which prints the title `set document(title: ..)` gives. An empty block is
 * the latter; it carries that title in `data-document-title` (class
 * `is-document-title`) for the app to show in its place.
 */
import { Node } from "@tiptap/core";
import { Plugin, PluginKey } from "@tiptap/pm/state";
import { Decoration, DecorationSet } from "@tiptap/pm/view";
import { documentTitle } from "./content";

const titleKey = new PluginKey("mycelDocumentTitle");

export const Title = Node.create({
  name: "title",
  group: "block",
  content: "inline*",
  defining: true,
  parseHTML() {
    return [{ tag: "h1[data-title]" }];
  },
  renderHTML() {
    return ["h1", { "data-title": "" }, 0];
  },
  addProseMirrorPlugins() {
    return [
      new Plugin({
        key: titleKey,
        props: {
          decorations(state) {
            const title = documentTitle(state.doc.attrs.template) ?? "Document title";
            const found: Decoration[] = [];
            state.doc.descendants((node, pos) => {
              if (node.type.name === "title" && node.content.size === 0) {
                found.push(Decoration.node(pos, pos + node.nodeSize, { class: "is-document-title", "data-document-title": title }));
              }
              return node.isBlock && !node.isTextblock;
            });
            return found.length ? DecorationSet.create(state.doc, found) : null;
          },
        },
      }),
    ];
  },
});
