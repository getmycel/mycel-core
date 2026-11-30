/** Image helpers: which dropped or pasted files count, and the slash item. */
import { describe, expect, test } from "bun:test";
import { filterSlashItems, imageFiles, imageSlashItem } from "../src/index";

const file = (name: string, type: string) => new File([new Uint8Array([1])], name, { type });

describe("images", () => {
  test("should_keep_only_image_files", () => {
    const files = [file("a.png", "image/png"), file("notes.txt", "text/plain"), file("b.svg", "image/svg+xml")];
    expect(imageFiles(files).map((f) => f.name)).toEqual(["a.png", "b.svg"]);
    expect(imageFiles(null)).toEqual([]);
  });

  test("should_find_the_image_slash_item_by_its_keywords", () => {
    const item = imageSlashItem(async () => []);
    expect(filterSlashItems("photo", [item]).map((i) => i.id)).toEqual(["image"]);
    expect(filterSlashItems("ima", [item]).map((i) => i.id)).toEqual(["image"]);
  });
});
