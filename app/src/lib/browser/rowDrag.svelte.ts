import { drag, dropVerdict, endDrag, getPane, type DragSource } from "$lib/shared/panes.svelte";
import type { Item, Listing } from "./listing.svelte";
import type { Selection } from "./selection.svelte";

/** Pixels the pointer moves before a press becomes a drag. */
const DRAG_THRESHOLD = 5;

/**
 * Pointer-driven drags: a plain drag moves/copies inside the app (onto a pane,
 * folder row or breadcrumb); Option/Alt-drag hands real files to
 * Finder/Explorer. (HTML5 drag-and-drop can't be used: Tauri's own file drop
 * handling disables it inside the window on Windows.)
 */
export class RowDrag {
  /** The click that ends a drag must not change the selection. */
  suppressClick = false;
  #press: { x: number; y: number; it: Item } | null = null;
  readonly #pane: { readonly paneKey: string };
  readonly #listing: Listing;
  readonly #selection: Selection;
  readonly #on: { source: () => DragSource; out: () => void };

  /** Folder in this pane an in-app drag would drop into (rows compare against it). */
  readonly over = $derived.by(() => (drag.target?.paneKey === this.#pane.paneKey ? drag.target.prefix : null));

  /** `source`: what is being dragged; `out`: start an Option/Alt-drag. */
  constructor(
    pane: { readonly paneKey: string },
    listing: Listing,
    selection: Selection,
    on: { source: () => DragSource; out: () => void },
  ) {
    this.#pane = pane;
    this.#listing = listing;
    this.#selection = selection;
    this.#on = on;
  }

  /** An in-app drag that started in this pane is in progress. */
  get active(): boolean {
    return drag.src?.paneKey === this.#pane.paneKey;
  }

  press(e: PointerEvent, it: Item) {
    if (e.button !== 0 || (e.target as HTMLElement).closest("input, button")) return;
    if (this.#listing.showDeleted || !this.#selection.isSelectable(it) || (it.kind === "file" && it.blob.deleted)) return;
    this.#press = { x: e.clientX, y: e.clientY, it };
  }

  move = (e: PointerEvent) => {
    if (this.active) {
      this.track(e);
      return;
    }
    if (!this.#press || drag.src) return;
    if (Math.hypot(e.clientX - this.#press.x, e.clientY - this.#press.y) < DRAG_THRESHOLD) return;
    const it = this.#press.it;
    this.#press = null;
    if (!this.#selection.has(it)) this.#selection.only(it);
    this.suppressClick = true;
    if (e.altKey) {
      this.#on.out();
      return;
    }
    drag.src = this.#on.source();
    this.track(e);
  };

  /** Work out the drop target under the cursor and what a drop would do. */
  track(e: PointerEvent | KeyboardEvent) {
    const src = drag.src;
    if (!src) return;
    if ("clientX" in e) {
      drag.x = e.clientX;
      drag.y = e.clientY;
    }
    const el = document.elementFromPoint(drag.x, drag.y) as HTMLElement | null;
    const paneEl = el?.closest<HTMLElement>("[data-pane]");
    const pane = paneEl?.dataset.pane ? getPane(paneEl.dataset.pane) : undefined;
    const loc = pane?.location() ?? null;
    const prefixAttr = el?.closest<HTMLElement>("[data-drop-prefix]")?.dataset.dropPrefix;
    const destPrefix = prefixAttr ?? loc?.prefix ?? "";
    const v = dropVerdict(src, loc, destPrefix, e);
    drag.mode = v.mode;
    drag.reason = pane
      ? v.reason
      : paneEl
        ? "Open a container in this pane to drop here."
        : "Drop on a pane, folder or breadcrumb.";
    const next = pane && !drag.reason ? { paneKey: pane.key, prefix: destPrefix } : null;
    // Reassign only when the target changes: every row reads it on each move.
    if (next?.paneKey !== drag.target?.paneKey || next?.prefix !== drag.target?.prefix) drag.target = next;
  }

  release = () => {
    this.#press = null;
    if (!this.active) return;
    const { src, target, mode } = drag;
    endDrag();
    setTimeout(() => (this.suppressClick = false), 0);
    if (src && target) getPane(target.paneKey)?.drop(src, target.prefix, mode);
  };

  dispose() {
    if (this.active) endDrag();
  }
}
