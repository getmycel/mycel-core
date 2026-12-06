/**
 * The workspaces kept on this device. Each has an id (the `workspace_id` a
 * server will scope its data by) and a prefix its storage names start with,
 * so workspaces sharing one store never see each other's pages.
 */
import * as Y from "yjs";
import type { DocStorage } from "./index";

/** One workspace on this device. */
export interface WorkspaceEntry {
  id: string;
  name: string;
  /**
   * What the workspace's storage names start with: `""` for the workspace
   * that existed before there were several (its data stays where it was),
   * `mycel-ws-<id>-` for the others.
   */
  prefix: string;
  /** Milliseconds since the epoch. */
  createdAt: number;
}

const REGISTRY = "mycel-workspaces";
/** The name the first workspace gets. */
export const FIRST_WORKSPACE_NAME = "Personal";

/** The list of workspaces on this device, kept in the same storage as they are. */
export class WorkspaceRegistry {
  private constructor(
    private readonly doc: Y.Doc,
    private readonly entries: Y.Map<WorkspaceEntry>,
    private readonly closeDoc: () => Promise<void>,
    private readonly now: () => number,
  ) {}

  /**
   * Open the registry in `storage`. When it is empty, the workspace that is
   * already there (or a fresh one) becomes the first entry, with no prefix.
   */
  static async open(storage: DocStorage, now: () => number = Date.now): Promise<WorkspaceRegistry> {
    const doc = new Y.Doc();
    const { close } = await storage.open(REGISTRY, doc);
    const registry = new WorkspaceRegistry(doc, doc.getMap<WorkspaceEntry>("workspaces"), close, now);
    if (registry.entries.size === 0) {
      const id = crypto.randomUUID();
      registry.entries.set(id, { id, name: FIRST_WORKSPACE_NAME, prefix: "", createdAt: now() });
    }
    return registry;
  }

  /**
   * Every workspace, oldest first. The original one (no prefix) always
   * leads: another made in the same millisecond would otherwise be ordered
   * by its random id.
   */
  list(): WorkspaceEntry[] {
    const original = (entry: WorkspaceEntry) => (entry.prefix === "" ? 0 : 1);
    return [...this.entries.values()].sort(
      (a, b) => original(a) - original(b) || a.createdAt - b.createdAt || a.id.localeCompare(b.id),
    );
  }

  get(id: string): WorkspaceEntry | undefined {
    return this.entries.get(id);
  }

  /** The workspace whose data was there before there were several (or the oldest). */
  first(): WorkspaceEntry {
    const all = this.list();
    return all.find((entry) => entry.prefix === "") ?? (all[0] as WorkspaceEntry);
  }

  /** Add an empty workspace; returns it. */
  create(name: string): WorkspaceEntry {
    const id = crypto.randomUUID();
    const entry: WorkspaceEntry = { id, name: name.trim() || "Untitled workspace", prefix: `mycel-ws-${id}-`, createdAt: this.now() };
    this.entries.set(id, entry);
    return entry;
  }

  /** Rename workspace `id`; an empty name is ignored. */
  rename(id: string, name: string): void {
    const entry = this.entries.get(id);
    const trimmed = name.trim();
    if (entry && trimmed) this.entries.set(id, { ...entry, name: trimmed });
  }

  /**
   * Take workspace `id` off the list; its stored data is the caller's to
   * erase (`Workspace.erase`). The last workspace can't be removed: returns
   * whether it was.
   */
  remove(id: string): boolean {
    if (!this.entries.has(id) || this.entries.size < 2) return false;
    this.entries.delete(id);
    return true;
  }

  /** Call `listener` when the list changes; returns the unsubscribe. */
  observe(listener: () => void): () => void {
    const handler = () => listener();
    this.entries.observe(handler);
    return () => this.entries.unobserve(handler);
  }

  async close(): Promise<void> {
    await this.closeDoc();
    this.doc.destroy();
  }
}
