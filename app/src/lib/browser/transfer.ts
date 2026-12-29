import { open } from "@tauri-apps/plugin-dialog";
import { api, type TransferItem, type TransferKind } from "$lib/api";
import type { Conflicts } from "./conflicts.svelte";
import type { Listing, Place } from "./listing.svelte";
import type { Selection } from "./selection.svelte";
import type { Status } from "./status.svelte";

/** Uploads into the folder shown and downloads of the selection. */
export class Transfer {
  readonly #place: Place;
  readonly #status: Status;
  readonly #listing: Listing;
  readonly #selection: Selection;
  readonly #conflicts: Conflicts;

  constructor(place: Place, status: Status, listing: Listing, selection: Selection, conflicts: Conflicts) {
    this.#place = place;
    this.#status = status;
    this.#listing = listing;
    this.#selection = selection;
    this.#conflicts = conflicts;
  }

  /** Plan, confirm conflicts, then queue. */
  async #run(kind: TransferKind, plan: () => Promise<TransferItem[]>) {
    const status = this.#status;
    const { accountId, container } = this.#place;
    status.planning = true;
    status.clear();
    try {
      const planned = await plan();
      if (planned.length === 0) {
        status.notice = kind === "upload" ? "Nothing to upload (empty folder?)." : "Nothing to download.";
        return;
      }
      const items = await this.#conflicts.resolve(planned, kind, (t) => (kind === "upload" ? t.blobName : t.localPath));
      if (items === null) return;
      const skipped = planned.length - items.length;
      if (items.length > 0) await api.startTransfers(kind, accountId, container, items);
      status.notice = `${items.length} file${items.length === 1 ? "" : "s"} queued for ${kind}${skipped ? `, ${skipped} skipped` : ""}.`;
    } catch (e) {
      status.fail(e);
    } finally {
      status.planning = false;
    }
  }

  upload(paths: string[], target = this.#listing.prefix) {
    if (paths.length === 0) return;
    const { accountId, container } = this.#place;
    void this.#run("upload", () => api.planUpload(accountId, container, target, paths)); // reports its own errors
  }

  pickFiles = async () => {
    const r = await open({ multiple: true, directory: false, title: "Upload files" });
    if (r) this.upload(Array.isArray(r) ? r : [r]);
  };

  pickFolder = async () => {
    const r = await open({ multiple: false, directory: true, title: "Upload folder" });
    if (r) this.upload(Array.isArray(r) ? r : [r]);
  };

  downloadSelected = async () => {
    const dest = await open({ multiple: false, directory: true, title: "Download to folder" });
    if (!dest || Array.isArray(dest)) return;
    const { accountId, container } = this.#place;
    const files = this.#listing.blobs
      .filter((b) => this.#selection.files.has(b.name))
      .map((b) => ({ name: b.name, size: b.size }));
    const dirs = [...this.#selection.folders];
    const current = this.#listing.prefix;
    void this.#run("download", () => api.planDownload(accountId, container, current, files, dirs, dest));
  };
}
