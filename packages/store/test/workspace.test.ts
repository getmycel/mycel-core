/** The local workspace: page index and page documents, over in-memory storage. */
import { describe, expect, test } from "bun:test";
import { Workspace, memoryStorage } from "../src/index";

/** A clock that ticks one millisecond per reading. */
const clock = () => {
  let t = 1_000;
  return () => t++;
};

describe("workspace", () => {
  test("should_list_pages_most_recently_updated_first", async () => {
    const ws = await Workspace.open(memoryStorage(), clock());
    const a = ws.create("A");
    const b = ws.create("B");
    ws.touch(a);
    expect(ws.list().map((p) => p.id)).toEqual([a, b]);
  });

  test("should_follow_auto_titles_until_renamed", async () => {
    const ws = await Workspace.open(memoryStorage(), clock());
    const id = ws.create();
    ws.touch(id, "From the heading");
    expect(ws.get(id)?.title).toBe("From the heading");
    ws.rename(id, "Mine");
    ws.touch(id, "Another heading");
    expect(ws.get(id)?.title).toBe("Mine");
  });

  test("should_follow_content_again_after_a_rename_is_cleared", async () => {
    const ws = await Workspace.open(memoryStorage(), clock());
    const id = ws.create();
    ws.rename(id, "Pinned");
    ws.followContent(id, "From the heading");
    ws.touch(id, "Edited heading");
    expect(ws.get(id)?.title).toBe("Edited heading");
  });

  test("should_keep_pages_and_content_across_sessions", async () => {
    const storage = memoryStorage();
    const first = await Workspace.open(storage, clock());
    const id = first.create("Kept");
    const page = await first.openPage(id);
    page.attrs.set("template", { name: "conf" });
    page.fragment.insert(0, [new (await import("yjs")).XmlText("hello")]);
    await page.close();
    await first.close();

    const second = await Workspace.open(storage);
    const again = await second.openPage(id);
    expect([second.get(id)?.title, again.attrs.get("template"), again.fragment.toString()]).toEqual([
      "Kept",
      { name: "conf" },
      "hello",
    ]);
  });

  test("should_remove_a_page_and_its_document", async () => {
    const storage = memoryStorage();
    const ws = await Workspace.open(storage);
    const id = ws.create();
    await (await ws.openPage(id)).close();
    await ws.remove(id);
    expect([ws.list().length, storage.names()]).toEqual([0, ["mycel-index"]]);
  });

  test("should_notify_observers_of_list_changes", async () => {
    const ws = await Workspace.open(memoryStorage());
    let calls = 0;
    const stop = ws.observe(() => calls++);
    ws.create();
    stop();
    ws.create();
    expect(calls).toBe(1);
  });
});

describe("page tree", () => {
  const titles = (pages: { title: string }[]) => pages.map((p) => p.title);

  test("should_nest_pages_and_folders_in_creation_order", async () => {
    const ws = await Workspace.open(memoryStorage(), clock());
    const folder = ws.createFolder("Notes");
    ws.create("First", { parentId: folder });
    const sub = ws.createFolder("Archive", folder);
    ws.create("Old", { parentId: sub });
    ws.create("Top");
    expect([titles(ws.children(null)), titles(ws.children(folder)), titles(ws.children(sub))]).toEqual([
      ["Notes", "Top"],
      ["First", "Archive"],
      ["Old"],
    ]);
  });

  test("should_list_ancestors_outermost_first", async () => {
    const ws = await Workspace.open(memoryStorage(), clock());
    const a = ws.createFolder("A");
    const b = ws.create("B", { parentId: a });
    const c = ws.create("C", { parentId: b });
    expect(titles(ws.ancestors(c))).toEqual(["A", "B"]);
  });

  test("should_move_before_a_sibling_or_to_the_end", async () => {
    const ws = await Workspace.open(memoryStorage(), clock());
    const one = ws.create("1");
    ws.create("2");
    const three = ws.create("3");
    ws.move(three, null, one);
    expect(titles(ws.children(null))).toEqual(["3", "1", "2"]);
    ws.move(three, null);
    expect(titles(ws.children(null))).toEqual(["1", "2", "3"]);
  });

  test("should_refuse_to_move_an_item_into_its_own_subtree", async () => {
    const ws = await Workspace.open(memoryStorage(), clock());
    const outer = ws.createFolder("Outer");
    const inner = ws.createFolder("Inner", outer);
    expect([ws.move(outer, inner), ws.move(outer, outer), ws.get(outer)?.parentId]).toEqual([false, false, null]);
  });

  test("should_remove_a_folder_with_everything_inside", async () => {
    const storage = memoryStorage();
    const ws = await Workspace.open(storage, clock());
    const folder = ws.createFolder("Gone");
    const page = ws.create("Child", { parentId: folder });
    await (await ws.openPage(page)).close();
    const kept = ws.create("Kept");
    await ws.remove(folder);
    expect([titles(ws.list()), storage.names().includes(`mycel-page-${page}`), ws.get(kept)?.title]).toEqual([
      ["Kept"],
      false,
      "Kept",
    ]);
  });

  test("should_keep_folder_names_when_content_changes", async () => {
    const ws = await Workspace.open(memoryStorage(), clock());
    const folder = ws.createFolder("Mine");
    ws.touch(folder, "Something else");
    expect(ws.get(folder)?.title).toBe("Mine");
  });

  test("should_list_starred_and_recent_pages", async () => {
    const ws = await Workspace.open(memoryStorage(), clock());
    const folder = ws.createFolder("F");
    const a = ws.create("A");
    ws.create("B");
    ws.setStarred(folder, true);
    ws.setStarred(a, true);
    expect([titles(ws.starred()), titles(ws.recent(1))]).toEqual([["A", "F"], ["B"]]);
  });

  test("should_read_index_entries_from_before_folders_existed", async () => {
    const storage = memoryStorage();
    const doc = new (await import("yjs")).Doc();
    const { close } = await storage.open("mycel-index", doc);
    doc.getMap("pages").set("old", { id: "old", title: "Old", titleSource: "auto", createdAt: 5, updatedAt: 5 });
    await close();
    const ws = await Workspace.open(storage);
    expect(ws.get("old")).toMatchObject({ kind: "page", parentId: null, starred: false, order: 5 });
  });
});
