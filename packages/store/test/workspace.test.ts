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
