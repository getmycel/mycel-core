/**
 * Images: the block node, its view, and getting image files into the
 * document by pasting, dropping or picking them.
 *
 * An image's `src` is a Typst path relative to the document, e.g.
 * `assets/photo.png`, which is what the exported `#image(..)` call needs.
 * Browsers can't load that path, so the view asks the host to `resolve` it
 * to a URL it can show (an object URL for a locally stored file). Storing
 * the file is the host's job too: `ImageFiles` hands it the files.
 */
import { Extension, type Editor, type NodeViewRenderer } from "@tiptap/core";
import Image, { type ImageOptions } from "@tiptap/extension-image";
import type { Node as PmNode } from "@tiptap/pm/model";
import { Plugin, PluginKey } from "@tiptap/pm/state";
import type { SlashItem } from "./slash";

/** Turns an image's `src` into a URL the browser can load, or `undefined` if there is none. */
export type ResolveImage = (src: string) => string | undefined | Promise<string | undefined>;

/** Attributes of an image block. */
export interface ImageAttrs {
  src: string;
  alt?: string | null;
}

/** `src` values the browser can load as they are. */
const LOADABLE = /^(?:https?:|data:|blob:)/i;

/** The image view: the picture, or the path when it can't be shown. */
function imageView(resolve: ResolveImage | undefined): NodeViewRenderer {
  return ({ node: initial }) => {
    const dom = document.createElement("div");
    dom.className = "image-view";
    dom.dataset.imageView = "";
    dom.contentEditable = "false";
    const img = document.createElement("img");
    img.draggable = false;
    const missing = document.createElement("span");
    missing.className = "image-missing";
    let node: PmNode = initial;
    /** Ignores results of `resolve` calls overtaken by a newer `src`. */
    let shown = 0;

    function show(src: string, alt: string, width: unknown) {
      img.alt = alt;
      // The width is Typst code (`50%`, `4cm`); most of it is valid CSS too.
      const css = typeof width === "string" && CSS.supports("width", width) ? width : "";
      img.style.width = css;
      const token = ++shown;
      const done = (url: string | undefined) => {
        if (token !== shown) return;
        if (url) {
          img.src = url;
          dom.replaceChildren(img);
        } else {
          missing.textContent = src ? `Image not found: ${src}` : "Empty image";
          dom.replaceChildren(missing);
        }
      };
      if (!src || LOADABLE.test(src) || !resolve) return done(src || undefined);
      const url = resolve(src);
      if (url instanceof Promise) url.then(done, () => done(undefined));
      else done(url);
    }

    show(String(node.attrs.src ?? ""), String(node.attrs.alt ?? ""), node.attrs.width);
    return {
      dom,
      update(next) {
        if (next.type !== node.type) return false;
        const changed = ["src", "alt", "width"].some((key) => next.attrs[key] !== node.attrs[key]);
        node = next;
        if (changed) show(String(next.attrs.src ?? ""), String(next.attrs.alt ?? ""), next.attrs.width);
        return true;
      },
      // Clicks select the node; nothing inside needs its own events.
      stopEvent: () => false,
      ignoreMutation: () => true,
    };
  };
}

/** Options of the image block. */
export interface MycelImageOptions {
  /** Shows project paths (`assets/x.png`); without it only URLs display. */
  resolve?: ResolveImage;
}

/** The image block (`#image("src", alt: .., width: ..)`). */
export const MycelImage = Image.extend<ImageOptions & MycelImageOptions>({
  addOptions() {
    return { ...(this.parent?.() as ImageOptions), inline: false, resolve: undefined };
  },
  addAttributes() {
    return { ...this.parent?.(), width: { default: null } };
  },
  addNodeView() {
    return imageView(this.options.resolve);
  },
});

/** Image files among `files` (by MIME type). */
export function imageFiles(files: FileList | readonly File[] | null | undefined): File[] {
  return Array.from(files ?? []).filter((file) => file.type.startsWith("image/"));
}

/** Options of `ImageFiles`. */
export interface ImageFilesOptions {
  /**
   * Image files were pasted (`pos` is `null`: at the selection) or dropped
   * at document position `pos`. The host stores them and inserts the images
   * with `insertImages`.
   */
  onFiles: (files: File[], pos: number | null) => void;
}

/** Hands pasted and dropped image files to the host instead of the default handling. */
export const ImageFiles = Extension.create<ImageFilesOptions>({
  name: "mycelImageFiles",
  addOptions() {
    return { onFiles: () => {} };
  },
  addProseMirrorPlugins() {
    const { options } = this;
    return [
      new Plugin({
        key: new PluginKey("mycelImageFiles"),
        props: {
          handlePaste(_view, event) {
            const files = imageFiles(event.clipboardData?.files);
            if (!files.length) return false;
            // A copied picture often comes with HTML pointing at its web
            // URL, which Typst can't load; the file itself is what we keep.
            event.preventDefault();
            options.onFiles(files, null);
            return true;
          },
          handleDrop(view, event, _slice, moved) {
            if (moved) return false;
            const files = imageFiles(event.dataTransfer?.files);
            if (!files.length) return false;
            event.preventDefault();
            const at = view.posAtCoords({ left: event.clientX, top: event.clientY });
            options.onFiles(files, at?.pos ?? null);
            return true;
          },
        },
      }),
    ];
  },
});

/** Insert image blocks at `pos`, or at the selection. */
export function insertImages(editor: Editor, images: readonly ImageAttrs[], pos: number | null = null): boolean {
  if (!images.length) return false;
  const content = images.map((attrs) => ({ type: "image", attrs: { src: attrs.src, alt: attrs.alt ?? null } }));
  const at = pos === null ? undefined : Math.min(pos, editor.state.doc.content.size);
  return at === undefined
    ? editor.chain().focus().insertContent(content).run()
    : editor.chain().focus().insertContentAt(at, content).run();
}

/**
 * The slash menu's "Image" item: `pick` lets the user choose files (and
 * stores them), then their images replace the empty paragraph.
 */
export function imageSlashItem(pick: () => Promise<readonly ImageAttrs[]>): SlashItem {
  return {
    id: "image",
    label: "Image",
    hint: "#image",
    keywords: "picture photo figure upload file",
    run: (editor) => {
      void pick().then((images) => editor.isDestroyed || insertImages(editor, images));
    },
  };
}
