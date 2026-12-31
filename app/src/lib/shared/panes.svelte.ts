// State shared by the panes of the workspace: a registry of open panes (for
// F5/F6 and drops), the in-app drag between panes, and "contents changed"
// notices so every pane showing a container refreshes after a change.
import type { PasteMode } from "$lib/api";
import { localBlock } from "./local";
import { parentOf } from "./paths";

/** Items being dragged (full blob names and folder prefixes). */
export interface DragSource {
  paneKey: string;
  accountId: string;
  container: string;
  blobs: string[];
  /** Sizes of `blobs`, in the same order. */
  sizes: number[];
  folders: string[];
}

export interface PaneLocation {
  accountId: string;
  container: string;
  prefix: string;
}

export interface PaneHandle {
  key: string;
  /** Position in the layout, for "next pane". */
  order: () => number;
  /** Folder shown, or null when the pane shows containers or search results. */
  location: () => PaneLocation | null;
  /** Copy or move `src` into `destPrefix` of this pane's container. */
  drop: (src: DragSource, destPrefix: string, mode: PasteMode) => void;
}

const panes = new Map<string, PaneHandle>();

export function registerPane(h: PaneHandle): () => void {
  panes.set(h.key, h);
  return () => {
    if (panes.get(h.key) === h) panes.delete(h.key);
  };
}

export function getPane(key: string): PaneHandle | undefined {
  return panes.get(key);
}

/** The next pane after `key` in layout order that is inside a container. */
export function nextPane(key: string): PaneHandle | null {
  const all = [...panes.values()].sort((a, b) => a.order() - b.order());
  const i = all.findIndex((p) => p.key === key);
  for (let step = 1; step < all.length; step++) {
    const p = all[(i + step) % all.length];
    if (p.location()) return p;
  }
  return null;
}

export interface Modifiers {
  altKey: boolean;
  metaKey: boolean;
  shiftKey: boolean;
}

/**
 * What a drop of `src` into `dest` would do. Finder rule: same container
 * moves, another container or account copies; Option/Alt forces copy, Cmd/Shift move.
 * Files of this computer are only ever copied.
 * `reason` is set when the drop isn't allowed.
 */
export function dropVerdict(
  src: DragSource,
  dest: PaneLocation | null,
  destPrefix: string,
  mods: Modifiers,
): { mode: PasteMode; reason: string } {
  const sameContainer = !!dest && dest.accountId === src.accountId && dest.container === src.container;
  let mode: PasteMode = sameContainer ? "move" : "copy";
  if (mods.altKey) mode = "copy";
  else if (mods.metaKey || mods.shiftKey) mode = "move";
  if (!dest) return { mode, reason: "Open a container to drop here." };
  const blocked = localBlock(src.accountId, dest.accountId, mode);
  if (blocked) return { mode, reason: blocked };
  if (sameContainer && src.folders.some((f) => destPrefix.startsWith(f))) {
    return { mode, reason: "Can't drop a folder into itself." };
  }
  if (sameContainer && [...src.blobs, ...src.folders].every((k) => parentOf(k) === destPrefix)) {
    return { mode, reason: "Already in this folder." };
  }
  return { mode, reason: "" };
}

/** The drag in progress (drawn by the page as a label at the cursor). */
export const drag = $state<{
  src: DragSource | null;
  x: number;
  y: number;
  /** Pane and folder under the cursor, if it is a place to drop. */
  target: { paneKey: string; prefix: string } | null;
  mode: PasteMode;
  reason: string;
}>({ src: null, x: 0, y: 0, target: null, mode: "copy", reason: "" });

export function endDrag() {
  drag.src = null;
  drag.target = null;
  drag.reason = "";
}

// ---------- contents changed ----------

type Listener = (accountId: string, container: string) => void;
const listeners = new Set<Listener>();

export function onContentChanged(fn: Listener): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

/** Tell every pane that `containers` changed, so those showing one refresh. */
export function contentChanged(accountId: string, ...containers: string[]) {
  for (const c of new Set(containers)) for (const fn of listeners) fn(accountId, c);
}
