/** Page files: content-addressed assets and the paths pages give them. */
import { describe, expect, test } from "bun:test";
import * as Y from "yjs";
import { Workspace, freePath, isProjectPath, memoryAssets, memoryStorage } from "../src/index";

const bytes = (...values: number[]) => new Uint8Array(values);

describe("assets", () => {
  test("should_give_the_same_key_to_the_same_bytes", async () => {
    const assets = memoryAssets();
    const a = await assets.put(bytes(1, 2, 3));
    const b = await assets.put(bytes(1, 2, 3));
    const c = await assets.put(bytes(4));
    expect(a).toBe(b);
    expect(a).not.toBe(c);
    expect(a).toMatch(/^[0-9a-f]{64}$/);
    expect([...((await assets.get(a))?.bytes ?? [])]).toEqual([1, 2, 3]);
  });

  test("should_return_nothing_for_an_unknown_key", async () => {
    expect(await memoryAssets().get("nope")).toBeUndefined();
  });
});

describe("freePath", () => {
  const files = () => new Y.Doc().getMap<string>("files");

  test("should_keep_a_safe_name_under_assets", () => {
    expect(freePath(files(), "Photo 1.PNG", "k")).toBe("assets/Photo-1.png");
    expect(freePath(files(), "café.jpg", "k")).toBe("assets/cafe.jpg");
    expect(freePath(files(), "../../etc", "k")).toBe("assets/etc");
    expect(freePath(files(), "", "k")).toBe("assets/file");
  });

  test("should_number_a_name_that_holds_other_content", () => {
    const map = files();
    map.set("assets/image.png", "a");
    map.set("assets/image-2.png", "b");
    expect(freePath(map, "image.png", "c")).toBe("assets/image-3.png");
  });

  test("should_reuse_the_path_of_the_same_content", () => {
    const map = files();
    map.set("assets/first.png", "same");
    expect(freePath(map, "pasted.png", "same")).toBe("assets/first.png");
  });
});

describe("isProjectPath", () => {
  test("should_accept_relative_paths_only", () => {
    expect(isProjectPath("assets/a.png")).toBe(true);
    expect(isProjectPath("refs.bib")).toBe(true);
    for (const bad of ["", "/abs.png", "../up.png", "a/../b", "a//b", "a\\b", "./a"]) {
      expect(isProjectPath(bad)).toBe(false);
    }
  });
});

describe("page files", () => {
  test("should_keep_a_pages_files_across_reopening", async () => {
    const ws = await Workspace.open(memoryStorage());
    const id = ws.create();
    const page = await ws.openPage(id);
    page.files.set("assets/a.png", "key");
    await page.close();
    const again = await ws.openPage(id);
    expect(again.files.toJSON()).toEqual({ "assets/a.png": "key" });
  });
});
