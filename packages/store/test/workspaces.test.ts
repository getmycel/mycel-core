/** Several workspaces in one store: the registry, separate names, settings. */
import { describe, expect, test } from "bun:test";
import { FIRST_WORKSPACE_NAME, Workspace, WorkspaceRegistry, memoryStorage } from "../src/index";

describe("workspaces", () => {
  test("should_register_the_existing_workspace_first_without_a_prefix", async () => {
    const registry = await WorkspaceRegistry.open(memoryStorage());
    const [first] = registry.list();
    expect(registry.list()).toHaveLength(1);
    expect(first?.name).toBe(FIRST_WORKSPACE_NAME);
    expect(first?.prefix).toBe("");
    expect(registry.first().id).toBe(first!.id);
  });

  test("should_keep_the_registry_when_opened_again", async () => {
    const storage = memoryStorage();
    const registry = await WorkspaceRegistry.open(storage);
    const made = registry.create("  Work  ");
    await registry.close();
    const again = await WorkspaceRegistry.open(storage);
    expect(again.list().map((entry) => entry.name)).toEqual([FIRST_WORKSPACE_NAME, "Work"]);
    expect(again.get(made.id)?.prefix).toBe(`mycel-ws-${made.id}-`);
  });

  test("should_keep_each_workspaces_pages_apart_in_one_storage", async () => {
    const storage = memoryStorage();
    const registry = await WorkspaceRegistry.open(storage);
    const work = registry.create("Work");
    const first = await Workspace.open(storage, Date.now, registry.first().prefix);
    const second = await Workspace.open(storage, Date.now, work.prefix);
    const mine = first.create("Mine");
    const theirs = second.create("Theirs");
    await (await second.openPage(theirs)).close();

    expect(first.list().map((page) => page.title)).toEqual(["Mine"]);
    expect(second.list().map((page) => page.title)).toEqual(["Theirs"]);
    expect(first.get(theirs)).toBeUndefined();
    expect(second.get(mine)).toBeUndefined();
    expect(storage.names()).toContain(`${work.prefix}mycel-index`);
    expect(storage.names()).toContain(`${work.prefix}mycel-page-${theirs}`);
    expect(storage.names()).toContain("mycel-index");
  });

  test("should_rename_but_not_to_an_empty_name", async () => {
    const registry = await WorkspaceRegistry.open(memoryStorage());
    const id = registry.first().id;
    registry.rename(id, "Home");
    registry.rename(id, "   ");
    expect(registry.get(id)?.name).toBe("Home");
  });

  test("should_default_settings_and_keep_a_changed_one", async () => {
    const storage = memoryStorage();
    const ws = await Workspace.open(storage);
    expect(ws.settings()).toEqual({ editorLook: "template" });
    let changes = 0;
    const stop = ws.observeSettings(() => changes++);
    ws.setSetting("editorLook", "mycel");
    stop();
    await ws.close();
    const again = await Workspace.open(storage);
    expect(again.settings().editorLook).toBe("mycel");
    expect(changes).toBe(1);
  });

  test("should_remove_a_workspace_but_never_the_last_one", async () => {
    const registry = await WorkspaceRegistry.open(memoryStorage());
    const first = registry.first();
    const work = registry.create("Work");
    expect(registry.remove("missing")).toBe(false);
    expect(registry.remove(first.id)).toBe(true);
    expect(registry.list().map((entry) => entry.id)).toEqual([work.id]);
    expect(registry.first().id).toBe(work.id);
    expect(registry.remove(work.id)).toBe(false);
    expect(registry.list()).toHaveLength(1);
  });

  test("should_erase_one_workspaces_documents_and_leave_the_others", async () => {
    const storage = memoryStorage();
    const registry = await WorkspaceRegistry.open(storage);
    const work = registry.create("Work");
    const first = await Workspace.open(storage, Date.now, "");
    const second = await Workspace.open(storage, Date.now, work.prefix);
    const kept = first.create("Kept");
    await (await first.openPage(kept)).close();
    const folder = second.createFolder("Folder");
    const gone = second.create("Gone", { parentId: folder });
    await (await second.openPage(gone)).close();
    await second.close();

    await Workspace.erase(storage, work.prefix);

    expect(storage.names().filter((name) => name.startsWith(work.prefix))).toEqual([]);
    expect(storage.names()).toContain(`mycel-page-${kept}`);
    expect(storage.names()).toContain("mycel-index");
    expect(first.list().map((page) => page.title)).toEqual(["Kept"]);
  });
});
