import { getCurrentWebview } from "@tauri-apps/api/webview";
import { api } from "$lib/api";
import { plural } from "$lib/shared/format";
import { isLocal } from "$lib/shared/local";
import { isMac } from "$lib/shared/platform";
import type { Listing, Place } from "./listing.svelte";
import type { Selection } from "./selection.svelte";
import type { Status } from "./status.svelte";

type PaneProps = Place & { readonly paneKey: string; readonly active: boolean };

/** Real files dragged between this pane and Finder / Explorer. */
export class FileDrag {
  /** Files from outside are over this pane. */
  over = $state(false);
  /** Folder they would be uploaded to. */
  target = $state<string | null>(null);

  readonly #pane: PaneProps;
  readonly #status: Status;
  readonly #listing: Listing;
  readonly #selection: Selection;
  readonly #upload: (paths: string[], target: string) => void;
  /** A drag from this window is in progress: its drop isn't an upload. */
  #draggingOut = false;
  #disposed = false;
  #unlistenDrop: (() => void) | null = null;
  #unlistenDragOut: (() => void) | null = null;

  constructor(
    pane: PaneProps,
    status: Status,
    listing: Listing,
    selection: Selection,
    upload: (paths: string[], target: string) => void,
  ) {
    this.#pane = pane;
    this.#status = status;
    this.#listing = listing;
    this.#selection = selection;
    this.#upload = upload;
  }

  /** Hand the selected files to Finder / Explorer. */
  startOut = async () => {
    const files = this.#selection.liveBlobs;
    const status = this.#status;
    if (files.length === 0) {
      status.notice = "Only files can be dragged out; use Download for folders.";
      return;
    }
    status.error = "";
    status.notice = this.#selection.folders.size > 0 ? "Folders can't be dragged out yet; use Download for them." : "";
    this.#draggingOut = true;
    try {
      const r = await api.dragOut(this.#pane.accountId, this.#pane.container, files);
      if (!r.started) {
        this.#draggingOut = false;
        status.notice = `Getting ${plural(r.downloading, "file")} ready; drag again when the download finishes.`;
      }
    } catch (e) {
      this.#draggingOut = false;
      status.fail(e);
    }
  };

  /** Folder of this pane at a position from Tauri, or null when it isn't over this pane. */
  #folderAt(pos: { x: number; y: number }): string | null {
    if (isLocal(this.#pane.accountId)) return null; // files can't be put here from outside yet
    // Tauri labels the position "physical", but on macOS wry passes view
    // points (already CSS pixels) unconverted; Windows gives real physical
    // pixels. Guessing the scale made Retina drops land on the left pane.
    const scale = isMac ? 1 : devicePixelRatio;
    const el = document.elementFromPoint(pos.x / scale, pos.y / scale) as HTMLElement | null;
    const pane = el?.closest<HTMLElement>("[data-pane]")?.dataset.pane;
    // Not over any pane (toolbar, transfer panel): the active pane takes it.
    if (!el || !pane) return this.#pane.active ? this.#listing.prefix : null;
    if (pane !== this.#pane.paneKey) return null;
    return el.closest<HTMLElement>("[data-drop-prefix]")?.dataset.dropPrefix ?? this.#listing.prefix;
  }

  async listen() {
    // The listeners arrive asynchronously; if the pane was closed (or its
    // container changed) meanwhile, remove them at once instead of leaking.
    const keep = (unlisten: () => void) => {
      if (this.#disposed) {
        unlisten();
        return null;
      }
      return unlisten;
    };
    this.#unlistenDragOut = keep(
      await api.onDragOutEnded(() => {
        this.#draggingOut = false;
        this.over = false;
      }),
    );
    if (this.#disposed) return;
    const unlisten = await getCurrentWebview().onDragDropEvent((e) => {
      // Our own files dragged out (and maybe back over the window) aren't uploads.
      if (this.#draggingOut) return;
      const p = e.payload;
      if (p.type === "enter" || p.type === "over") {
        this.target = this.#folderAt(p.position);
        this.over = this.target !== null;
      } else if (p.type === "leave") {
        this.#left();
      } else if (p.type === "drop") {
        const target = this.#folderAt(p.position);
        this.#left();
        if (target !== null) this.#upload(p.paths, target);
      }
    });
    this.#unlistenDrop = keep(unlisten);
  }

  #left() {
    this.over = false;
    this.target = null;
  }

  dispose() {
    this.#disposed = true;
    this.#unlistenDrop?.();
    this.#unlistenDragOut?.();
  }
}
