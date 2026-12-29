import { open as pickFile } from "@tauri-apps/plugin-dialog";
import { api, toError, type BlobEntry } from "$lib/api";
import { plural } from "$lib/shared/format";
import { leaf } from "$lib/shared/paths";
import { isMac } from "$lib/shared/platform";
import type { Listing, Place } from "./listing.svelte";
import type { Selection } from "./selection.svelte";
import type { Status } from "./status.svelte";

/** Opening folders and files: default app, chosen app, Quick Look. */
export class Open {
  readonly #place: Place;
  readonly #status: Status;
  readonly #listing: Listing;
  readonly #selection: Selection;

  constructor(place: Place, status: Status, listing: Listing, selection: Selection) {
    this.#place = place;
    this.#status = status;
    this.#listing = listing;
    this.#selection = selection;
  }

  selected = () => {
    if (!this.#selection.canOpen) return;
    // Both report their own errors.
    if (this.#selection.folders.size === 1) void this.#listing.load([...this.#selection.folders][0]);
    else void this.files(this.#selection.liveBlobs);
  };

  /** Download each blob to the cache (unless current) and open it. */
  async files(list: BlobEntry[], withApp: string | null = null) {
    const status = this.#status;
    status.clear();
    let downloading = 0;
    const keptLocal: string[] = [];
    const failures: string[] = [];
    for (const b of list) {
      try {
        const r = await api.openBlob(this.#place.accountId, this.#place.container, b, withApp);
        if (r.downloading) downloading++;
        if (r.localChanges) keptLocal.push(leaf(b.name));
      } catch (e) {
        const err = toError(e);
        if (err.code === "sign_in_required") return status.fail(err);
        failures.push(`${leaf(b.name)}: ${err.message}`);
      }
    }
    if (failures.length) status.error = failures.slice(0, 5).join("\n");
    const ok = list.length - failures.length;
    if (downloading > 0) {
      status.notice = `Downloading ${plural(downloading, "file")}; ${downloading === 1 ? "it opens" : "they open"} when the download finishes.`;
    } else if (ok > 0) {
      status.notice = ok === 1 ? `Opened ${leaf(list[0].name)}.` : `Opened ${plural(ok, "file")}.`;
    }
    if (keptLocal.length) {
      status.notice += ` Opened your edited copy of ${keptLocal.join(", ")}: it has changes not uploaded, and Azure has a newer version.`;
    }
  }

  withApp = async () => {
    const files = this.#selection.liveBlobs;
    const b = files[0];
    if (!b || files.length !== 1) return;
    const app = await pickFile({
      title: `Open ${leaf(b.name)} with`,
      multiple: false,
      directory: false,
      defaultPath: isMac ? "/Applications" : undefined,
      filters: isMac ? undefined : [{ name: "Programs", extensions: ["exe"] }],
    });
    if (!app || Array.isArray(app)) return;
    void this.files([b], app); // reports its own errors
  };

  /** macOS Quick Look (Space) for one selected file. */
  quickLook = async () => {
    const b = this.#selection.liveBlobs[0];
    if (!isMac || this.#listing.showDeleted || !b || this.#selection.count !== 1) return;
    this.#status.error = "";
    try {
      const r = await api.quickLookBlob(this.#place.accountId, this.#place.container, b);
      this.#status.notice = r.downloading ? `Downloading ${leaf(b.name)} for Quick Look…` : "";
    } catch (e) {
      this.#status.fail(e);
    }
  };
}
