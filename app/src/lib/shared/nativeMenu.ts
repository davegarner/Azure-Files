import { Menu, type MenuItemOptions, type PredefinedMenuItemOptions } from "@tauri-apps/api/menu";

export type MenuEntry = MenuItemOptions | PredefinedMenuItemOptions;

export const SEPARATOR: PredefinedMenuItemOptions = { item: "Separator" };

/** Names as menu text: a single "&" would mark a keyboard mnemonic. */
export const menuText = (s: string) => s.replaceAll("&", "&&");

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
