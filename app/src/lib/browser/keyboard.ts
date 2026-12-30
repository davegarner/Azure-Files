import type { Command } from "$lib/shared/commands";
import { endDrag } from "$lib/shared/panes.svelte";
import { isMac } from "$lib/shared/platform";
import type { Browser } from "./browser.svelte";
import { browserCommands } from "./commands";

function isTextField(t: HTMLElement): boolean {
  const textInput = t.tagName === "INPUT" && (t as HTMLInputElement).type !== "checkbox";
  return t.isContentEditable || textInput || t.tagName === "TEXTAREA" || t.tagName === "SELECT";
}

function runIfEnabled(cmd: Command | undefined) {
  if (cmd?.enabled) cmd.run();
}

/** The list or grid on screen. */
export interface ItemView {
  /** Scroll an item into view. */
  reveal(key: string): void;
  /** Items next to each other in a grid. */
  columns?(): number;
}

/** Shortcuts of the active pane. `find` goes to the filter box. */
export function handleKey(e: KeyboardEvent, b: Browser, view: ItemView | null, find: () => void) {
  // Escape cancels a drag; modifier changes update what it would do.
  if (b.rowDrag.active) {
    if (e.key === "Escape") endDrag();
    else b.rowDrag.track(e);
    e.preventDefault();
    return;
  }
  if (!b.props.active) return;
  // Leave keys alone while a dialog is open or a text field has focus.
  if (document.querySelector(".backdrop")) return;
  const t = e.target as HTMLElement;
  if ((isMac ? e.metaKey : e.ctrlKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "f") {
    e.preventDefault();
    find();
    return;
  }
  if (isTextField(t)) return;

  const { copy, open, selection } = b;
  const move = (delta: number) => {
    const key = selection.move(delta, e.shiftKey);
    if (key !== null) view?.reveal(key);
  };
  const columns = view?.columns?.() ?? 1;
  const mod = isMac ? e.metaKey : e.ctrlKey;
  const k = e.key;
  let handled = true;
  // e.code for letters: Option changes e.key on macOS (Option+V is "√").
  if (k === "F5" && !mod) copy.toNextPane("copy");
  else if (k === "F6" && !mod) copy.toNextPane("move");
  else if (mod && e.code === "KeyC" && !e.altKey) copy.toClipboard("copy");
  else if (mod && e.code === "KeyX" && !e.altKey) copy.toClipboard("move");
  else if (mod && e.code === "KeyV") void copy.paste(isMac && e.altKey);
  else if (isMac && mod && e.code === "KeyD") copy.duplicate();
  else if (isMac && k === " " && !mod && !e.altKey && t.tagName !== "INPUT") void open.quickLook();
  else if (mod && k.toLowerCase() === "a") selection.selectAll();
  else if (k === "Escape") selection.clear();
  else if (isMac && mod && k === "ArrowUp") b.up();
  else if (isMac && mod && (k === "ArrowDown" || k.toLowerCase() === "o")) open.selected();
  else if (!isMac && e.altKey && k === "ArrowUp") b.up();
  else if (!isMac && !e.altKey && !mod && k === "Backspace") b.up();
  else if (k === "ArrowDown" && !mod && !e.altKey) move(columns);
  else if (k === "ArrowUp" && !mod && !e.altKey) move(-columns);
  else if (view?.columns && k === "ArrowRight" && !mod && !e.altKey) move(1);
  else if (view?.columns && k === "ArrowLeft" && !mod && !e.altKey) move(-1);
  else if (isMac ? mod && k.toLowerCase() === "i" : e.altKey && k === "Enter") b.edit.showProperties();
  else if (!isMac && k === "Enter" && !e.altKey && !mod) open.selected();
  else if (isMac ? k === "Enter" && !mod : k === "F2") runIfEnabled(browserCommands(b).rename);
  else if (isMac ? (mod && k === "Backspace") || k === "Delete" : k === "Delete") runIfEnabled(browserCommands(b).delete);
  else handled = false;
  if (handled) e.preventDefault();
}
