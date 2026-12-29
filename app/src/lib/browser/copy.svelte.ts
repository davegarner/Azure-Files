import { api, type PasteMode, type RenameItem } from "$lib/api";
import { clipboard } from "$lib/shared/clipboard.svelte";
import { plural } from "$lib/shared/format";
import { contentChanged, dropVerdict, nextPane, type DragSource } from "$lib/shared/panes.svelte";
import type { Conflicts } from "./conflicts.svelte";
import type { Listing, Place } from "./listing.svelte";
import type { Selection } from "./selection.svelte";
import type { Status } from "./status.svelte";

/** Copy, cut, paste, duplicate, and copy / move to another pane. */
export class Copy {
  readonly #place: Place & { readonly paneKey: string };
  readonly #status: Status;
  readonly #listing: Listing;
  readonly #selection: Selection;
  readonly #conflicts: Conflicts;

  /** Cut rows in this view are shown dimmed until pasted. */
  readonly cutKeys = $derived.by(() => {
    const clip = clipboard.clip;
    const cutHere =
      clip?.mode === "move" && clip.accountId === this.#place.accountId && clip.container === this.#place.container;
    return new Set(cutHere ? [...clip.blobs, ...clip.folders] : []);
  });

  constructor(
    place: Place & { readonly paneKey: string },
    status: Status,
    listing: Listing,
    selection: Selection,
    conflicts: Conflicts,
  ) {
    this.#place = place;
    this.#status = status;
    this.#listing = listing;
    this.#selection = selection;
    this.#conflicts = conflicts;
  }

  /** Why the clipboard can't be pasted here; empty when it can. */
  get blockedReason(): string {
    const clip = clipboard.clip;
    if (!clip) return "Nothing to paste.";
    return clip.accountId !== this.#place.accountId ? "Paste between storage accounts isn't supported yet." : "";
  }

  /** The selection, as something to drag or send to a pane. */
  source(): DragSource {
    const { paneKey, accountId, container } = this.#place;
    return { paneKey, accountId, container, ...this.#selection.names };
  }

  toClipboard(mode: PasteMode) {
    if (!this.#selection.canCopy) return;
    const { accountId, container } = this.#place;
    clipboard.clip = { mode, accountId, container, ...this.#selection.names };
    const count = this.#selection.count;
    this.#status.error = "";
    this.#status.notice =
      mode === "move"
        ? `Cut ${plural(count, "item")}; paste in another folder to move ${count === 1 ? "it" : "them"}.`
        : `Copied ${plural(count, "item")}.`;
  }

  /** Plan, confirm conflicts, then copy or move items into `destPrefix`. False unless all of it worked. */
  async into(
    destPrefix: string,
    src: { container: string; blobs: string[]; folders: string[] },
    mode: PasteMode,
  ): Promise<boolean> {
    const status = this.#status;
    const { accountId, container } = this.#place;
    status.clear();
    status.planning = true;
    let plan: RenameItem[];
    try {
      plan = await api.planPaste(accountId, src.container, src.blobs, src.folders, container, destPrefix, mode);
    } catch (e) {
      status.fail(e);
      return false;
    } finally {
      status.planning = false;
    }
    const items = await this.#conflicts.resolve(plan, "paste", (t) => t.to);
    if (items === null) return false;
    if (items.length === 0) {
      status.notice = "Nothing pasted.";
      return false;
    }
    status.working = true;
    try {
      const r = await api.runPaste(accountId, src.container, container, items, src.folders, mode);
      const skipped = plan.length - items.length;
      status.notice = `${mode === "move" ? "Moved" : "Copied"} ${plural(r.succeeded, "item")}${skipped ? `, ${skipped} skipped` : ""}${r.failed.length ? `, ${r.failed.length} failed` : ""}.`;
      if (r.failed.length) status.failures(r.failed);
      contentChanged(accountId, container, src.container);
      return r.failed.length === 0;
    } catch (e) {
      status.fail(e);
      return false;
    } finally {
      status.working = false;
    }
  }

  /** `asMove`: macOS Cmd+Option+V moves items that were copied. */
  async paste(asMove = false) {
    const clip = clipboard.clip;
    if (!clip || this.#listing.showDeleted || this.#status.busy) return;
    if (this.blockedReason) {
      this.#status.error = this.blockedReason;
      return;
    }
    const mode: PasteMode = asMove ? "move" : clip.mode;
    const ok = await this.into(this.#listing.prefix, clip, mode);
    // As in Finder/Explorer, moved items can't be pasted again.
    if (ok && mode === "move" && clipboard.clip === clip) clipboard.clip = null;
  }

  duplicate = () => {
    if (!this.#selection.canCopy || this.#status.busy) return;
    void this.into(this.#listing.prefix, this.source(), "copy"); // reports its own errors
  };

  /** F5 / F6: copy or move the selection to the next pane's folder. */
  toNextPane(mode: PasteMode) {
    if (!this.#selection.canCopy) return;
    const target = nextPane(this.#place.paneKey);
    const loc = target?.location();
    if (!target || !loc) {
      this.#status.error = "Open a container in another pane first.";
      return;
    }
    const src = this.source();
    const v = dropVerdict(src, loc, loc.prefix, { altKey: mode === "copy", metaKey: mode === "move", shiftKey: false });
    if (v.reason) {
      this.#status.error = v.reason;
      return;
    }
    target.drop(src, loc.prefix, mode);
  }
}
