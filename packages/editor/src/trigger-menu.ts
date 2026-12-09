/**
 * A menu opened by typing a trigger (`@`, `[[`): the text after it filters
 * the items, arrows move the highlight, Enter/Tab runs one and Escape keeps
 * the typed text. Reports the block menu's state shape (`SlashMenuState`), so
 * a host shows every such menu in one popup; each item replaces the
 * trigger and query itself.
 */
import type { Editor } from "@tiptap/core";
import { type EditorState, Plugin, type PluginKey } from "@tiptap/pm/state";
import type { SlashItem, SlashMenuState } from "./slash";

/** The trigger and query before the caret, and the range they cover. */
export interface TriggerMatch {
  /** The whole typed text, trigger included (e.g. `[[intro`). */
  text: string;
  /** The text after the trigger, used to filter. */
  query: string;
  from: number;
  to: number;
}

interface TriggerState {
  open?: SlashMenuState;
  /** Escape closes the menu while the typed text keeps growing from this. */
  dismissed?: string;
}

/** Options shared by trigger menus. */
export interface TriggerMenuOptions {
  /** Called whenever the menu opens, closes, filters or moves its highlight. */
  onChange: (state: SlashMenuState | undefined) => void;
  /** DOM id of the host's listbox (for `aria-controls`); items get `${listboxId}-${index}`. */
  listboxId: string;
}

/** The text of the caret's textblock before a collapsed caret (up to `max` characters), if it may hold a trigger. */
export function textBeforeCaret(state: EditorState, max = 64): { text: string; pos: number } | undefined {
  const { selection } = state;
  if (!selection.empty) return undefined;
  const { $from } = selection;
  if (!$from.parent.isTextblock || $from.parent.type.spec.code) return undefined;
  const text = $from.parent.textBetween(Math.max(0, $from.parentOffset - max), $from.parentOffset, undefined, "￼");
  return { text, pos: $from.pos };
}

/**
 * A plugin running a trigger menu: `find` locates the typed trigger, `items`
 * lists what matches it, and `first` picks the item highlighted when the
 * query changes (the first one by default).
 */
export function triggerMenuPlugin(
  key: PluginKey<TriggerState>,
  editor: Editor,
  options: TriggerMenuOptions,
  find: (state: EditorState) => TriggerMatch | undefined,
  items: (match: TriggerMatch) => SlashItem[],
  first: (items: readonly SlashItem[]) => number = () => 0,
): Plugin<TriggerState> {
  let last: SlashMenuState | undefined;
  return new Plugin<TriggerState>({
    key,
    state: {
      init: () => ({}),
      apply(tr, prev, _old, state) {
        const meta = tr.getMeta(key) as { move?: number; dismiss?: boolean } | undefined;
        const found = find(state);
        if (!found || !editor.isEditable) return {};
        if (meta?.dismiss) return { dismissed: found.text };
        if (prev.dismissed !== undefined && found.text.startsWith(prev.dismissed)) return { dismissed: prev.dismissed };
        const list = items(found);
        if (!list.length) return {};
        const before = prev.open?.query === found.query ? prev.open.active : first(list);
        const active = (before + (meta?.move ?? 0) + list.length) % list.length;
        return { open: { query: found.query, items: list, active, from: found.from, to: found.to } };
      },
    },
    view: () => ({
      update(view) {
        const open = key.getState(view.state)?.open;
        if (open !== last) {
          last = open;
          options.onChange(open);
        }
      },
      destroy: () => options.onChange(undefined),
    }),
    props: {
      handleKeyDown(view, event) {
        const open = key.getState(view.state)?.open;
        if (!open || event.isComposing) return false;
        const move = { ArrowDown: 1, ArrowUp: -1 }[event.key];
        if (move) {
          view.dispatch(view.state.tr.setMeta(key, { move }));
          return true;
        }
        if (event.key === "Escape") {
          view.dispatch(view.state.tr.setMeta(key, { dismiss: true }));
          return true;
        }
        if (event.key === "Enter" || event.key === "Tab") {
          open.items[open.active]?.run(editor);
          return true;
        }
        return false;
      },
      attributes(state): Record<string, string> {
        const open = key.getState(state)?.open;
        if (!open) return {};
        return {
          "aria-expanded": "true",
          "aria-controls": options.listboxId,
          "aria-activedescendant": `${options.listboxId}-${open.active}`,
        };
      },
    },
  });
}
