import { Menu, type MenuItemOptions, type PredefinedMenuItemOptions } from "@tauri-apps/api/menu";
import type { Command } from "$lib/shared/commands";
import { isMac } from "$lib/shared/platform";
import type { Browser } from "./browser.svelte";
import { browserCommands } from "./commands";

type MenuEntry = MenuItemOptions | PredefinedMenuItemOptions;

const SEP: PredefinedMenuItemOptions = { item: "Separator" };
// Shortcut hints shown in the menu; the keys themselves are handled in keyboard.ts.
const KEYS = isMac
  ? { open: "Cmd+O", rename: "Enter", props: "Cmd+I", del: "Cmd+Backspace" }
  : { open: "Enter", rename: "F2", props: "Alt+Enter", del: "Delete" };

/** Menu item for a command: enabled and run exactly as the button bar does. */
function entry(cmd: Command | undefined, text: string, accelerator?: string): MenuEntry {
  return { text, enabled: !!cmd?.enabled, accelerator, action: () => cmd?.run() };
}

/** Right-click on a row. */
export function selectionMenu(b: Browser): MenuEntry[] {
  const c = browserCommands(b);
  if (b.listing.showDeleted) {
    return [entry(c.restore, c.restore?.label ?? "Restore"), entry(c.purge, "Delete Permanently…")];
  }
  return [
    entry(c.open, "Open", KEYS.open),
    { text: "Open With…", enabled: b.selection.isOneFile, action: b.open.withApp },
    ...(c.view ? [entry(c.view, "Quick Look", "Space")] : []),
    SEP,
    entry(c.download, `${c.download?.label}…`),
    entry(c.rename, "Rename…", KEYS.rename),
    SEP,
    entry(c.cut, "Cut", "CmdOrCtrl+X"),
    entry(c.copy, "Copy", "CmdOrCtrl+C"),
    entry(c.paste, c.paste?.label ?? "Paste", "CmdOrCtrl+V"),
    entry(c.duplicate, "Duplicate", isMac ? "Cmd+D" : undefined),
    SEP,
    entry(c.properties, "Properties", KEYS.props),
    SEP,
    entry(c.delete, `${c.delete?.label}…`, KEYS.del),
  ];
}

/** Right-click outside the rows. */
export function backgroundMenu(b: Browser): MenuEntry[] {
  // Always enabled here (the bar's Refresh waits for a load to finish).
  const refreshItem: MenuEntry = { text: "Refresh", action: b.listing.refresh };
  if (b.listing.showDeleted) return [refreshItem];
  const c = browserCommands(b);
  return [
    entry(c.newFolder, "New Folder…"),
    SEP,
    entry(c.upload, "Upload Files…"),
    entry(c.uploadFolder, "Upload Folder…"),
    SEP,
    entry(c.paste, c.paste?.label ?? "Paste", "CmdOrCtrl+V"),
    SEP,
    refreshItem,
    { text: "Select All", enabled: b.listing.items.length > 0, accelerator: "CmdOrCtrl+A", action: b.selection.selectAll },
  ];
}

/** Shows native menus, freeing the previous one. */
export class ContextMenu {
  #last: Menu | null = null;

  async show(entries: MenuEntry[]) {
    const old = this.#last;
    this.#last = await Menu.new({ items: entries });
    old?.close().catch(() => {});
    await this.#last.popup();
  }

  dispose() {
    this.#last?.close().catch(() => {});
  }
}
