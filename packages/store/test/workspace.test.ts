/** The local workspace: page index and page documents, over in-memory storage. */
import { describe, expect, test } from "bun:test";
import * as Y from "yjs";
import { PAGE_LINK_PREFIX, Workspace, memoryStorage, pageLinkTarget } from "../src/index";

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

describe("library", () => {
  const pkg = (version: string) => ({
    spec: `@local/thesis:${version}`,
    name: "thesis",
    version,
    description: "",
    archive: `archive-${version}`,
    thumbnail: `thumb-${version}`,
    isTemplate: true,
  });

  test("should_list_packages_by_name_then_newest_version", async () => {
    const ws = await Workspace.open(memoryStorage(), clock());
    ws.addPackage(pkg("0.9.0"));
    ws.addPackage(pkg("0.10.0"));
    expect(ws.packages().map((p) => p.version)).toEqual(["0.10.0", "0.9.0"]);
  });

  test("should_keep_library_assets_when_collecting", async () => {
    const ws = await Workspace.open(memoryStorage(), clock());
    ws.addPackage(pkg("1.0.0"));
    ws.addFont("font-key", "Aptos.ttf");
    const used = await ws.usedAssets();
    expect(["archive-1.0.0", "thumb-1.0.0", "font-key"].every((key) => used.has(key))).toBe(true);
  });

  test("should_release_assets_of_removed_entries", async () => {
    const ws = await Workspace.open(memoryStorage(), clock());
    ws.addPackage(pkg("1.0.0"));
    ws.addFont("font-key", "Aptos.ttf");
    ws.removePackage("@local/thesis:1.0.0");
    ws.removeFont("font-key");
    expect((await ws.usedAssets()).size).toBe(0);
  });

  test("should_keep_a_fonts_first_name", async () => {
    const ws = await Workspace.open(memoryStorage(), clock());
    ws.addFont("k", "Aptos.ttf");
    ws.addFont("k", "copy.ttf");
    expect(ws.fonts().map((f) => f.fileName)).toEqual(["Aptos.ttf"]);
  });

  test("should_tell_observers_about_library_changes", async () => {
    const ws = await Workspace.open(memoryStorage(), clock());
    let calls = 0;
    const stop = ws.observeLibrary(() => calls++);
    ws.addFont("k", "Aptos.ttf");
    ws.addPackage(pkg("1.0.0"));
    stop();
    ws.removeFont("k");
    expect(calls).toBe(2);
  });

  describe("page links", () => {
    /** Append a paragraph linking to `target` (as y-prosemirror stores a link mark). */
    const addLink = (fragment: Y.XmlFragment, target: string, text = "see") => {
      const paragraph = new Y.XmlElement("paragraph");
      const run = new Y.XmlText();
      paragraph.insert(0, [run]);
      fragment.push([paragraph]);
      run.insert(0, "Read ");
      run.insert(5, text, { link: { href: pageLinkHref(target) } });
    };
    const pageLinkHref = (id: string) => `${PAGE_LINK_PREFIX}${id}`;

    test("should_read_a_page_id_from_a_page_link_only", () => {
      expect(pageLinkTarget("mycel://page/abc")).toBe("abc");
      expect(pageLinkTarget("mycel://page/abc#part")).toBe("abc");
      expect(pageLinkTarget("https://example.com")).toBeUndefined();
      expect(pageLinkTarget("mycel://page/")).toBeUndefined();
      expect(pageLinkTarget(undefined)).toBeUndefined();
    });

    test("should_list_pages_linking_to_a_page_once_it_closes", async () => {
      const ws = await Workspace.open(memoryStorage(), clock());
      const target = ws.create("Target");
      const a = ws.create("Alpha");
      const b = ws.create("Beta");
      for (const id of [b, a]) {
        const page = await ws.openPage(id);
        addLink(page.fragment, target);
        addLink(page.fragment, target, "again");
        await page.close();
      }
      expect(ws.linkedFrom(target).map((p) => p.title)).toEqual(["Alpha", "Beta"]);
      expect(ws.linksFrom(a).map((p) => p.id)).toEqual([target]);
      expect(ws.linkedFrom(a)).toEqual([]);
    });

    test("should_index_links_a_moment_after_an_edit", async () => {
      const ws = await Workspace.open(memoryStorage(), clock());
      const target = ws.create("Target");
      const page = await ws.openPage(ws.create("Source"));
      let changes = 0;
      const stop = ws.observe(() => changes++);
      addLink(page.fragment, target);
      expect(ws.linkedFrom(target)).toEqual([]);
      await Bun.sleep(450);
      expect(ws.linkedFrom(target).map((p) => p.title)).toEqual(["Source"]);
      expect(changes).toBeGreaterThan(0);
      stop();
      await page.close();
    });

    test("should_drop_a_removed_pages_links_and_ignore_self_links", async () => {
      const ws = await Workspace.open(memoryStorage(), clock());
      const target = ws.create("Target");
      const source = ws.create("Source");
      for (const id of [source, target]) {
        const page = await ws.openPage(id);
        addLink(page.fragment, target);
        await page.close();
      }
      expect(ws.linkedFrom(target).map((p) => p.id)).toEqual([source]);
      await ws.remove(source);
      expect(ws.linkedFrom(target)).toEqual([]);
    });

    test("should_index_pages_not_opened_since_links_were_indexed", async () => {
      const storage = memoryStorage();
      const ws = await Workspace.open(storage, clock());
      const target = ws.create("Target");
      const source = ws.create("Source");
      const page = await ws.openPage(source);
      addLink(page.fragment, target);
      await page.close();
      // As if the page was last edited before links were indexed.
      ws["pageLinks"].delete(source);
      expect(ws.linkedFrom(target)).toEqual([]);
      expect(await ws.indexLinks()).toBe(2);
      expect(ws.linkedFrom(target).map((p) => p.id)).toEqual([source]);
      expect(await ws.indexLinks()).toBe(0);
    });
  });
});

describe("plugins and allowed hosts", () => {
  const card = {
    spec: "@preview/cards:0.1.0",
    description: "Cards",
    hosts: ["API.Example.com"],
    commands: [{ name: "card", label: "A card", description: null, call: "card", args: [] }],
  };

  test("should_keep_installed_plugins_with_lowercased_hosts_across_reopening", async () => {
    const storage = memoryStorage();
    const ws = await Workspace.open(storage, () => 7);
    ws.installPlugin(card);
    await ws.close();
    const again = await Workspace.open(storage);
    expect(again.plugins()).toEqual([{ ...card, hosts: ["api.example.com"], installedAt: 7 }]);
    again.removePlugin(card.spec);
    expect(again.plugins()).toEqual([]);
  });

  test("should_allow_and_forget_hosts_and_tell_observers", async () => {
    const ws = await Workspace.open(memoryStorage());
    let changes = 0;
    const stop = ws.observePermissions(() => changes++);
    ws.allowHost("Data.Example.org");
    ws.installPlugin(card);
    expect(ws.allowedHosts()).toEqual(["data.example.org"]);
    ws.forgetHost("data.example.org");
    expect(ws.allowedHosts()).toEqual([]);
    stop();
    ws.allowHost("x.example");
    expect(changes).toBe(3);
  });
});

describe("open files", () => {
  test("should_keep_file_pages_out_of_the_tree_recent_and_starred", async () => {
    const ws = await Workspace.open(memoryStorage(), clock());
    const page = ws.create("Notes");
    const file = ws.create("Thesis");
    ws.setStarred(file, true);
    ws.setFile(file, "/home/me/thesis.mycel");
    expect(ws.children(null).map((p) => p.id)).toEqual([page]);
    expect(ws.recent().map((p) => p.id)).toEqual([page]);
    expect(ws.starred()).toEqual([]);
    expect(ws.openFiles().map((p) => p.file)).toEqual(["/home/me/thesis.mycel"]);
  });

  test("should_bring_a_page_back_into_the_tree_when_its_file_is_cleared", async () => {
    const ws = await Workspace.open(memoryStorage(), clock());
    const id = ws.create("Thesis");
    ws.setFile(id, "/home/me/thesis.typ");
    ws.setFile(id, null);
    expect(ws.children(null).map((p) => p.id)).toEqual([id]);
    expect(ws.openFiles()).toEqual([]);
  });
});
