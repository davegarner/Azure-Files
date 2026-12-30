import { api, toError, type BulkResult, type Features } from "$lib/api";
import { plural } from "$lib/shared/format";
import { contentChanged } from "$lib/shared/panes.svelte";
import type { Place } from "./listing.svelte";
import type { Selection } from "./selection.svelte";
import type { Status } from "./status.svelte";

/** What only some accounts can do: share links, access tiers, details, earlier versions. */
export class Extras {
  /** Null until read. */
  features = $state<Features | null>(null);
  /** Which dialog is open, and for which item. */
  sharing = $state<string | null>(null);
  versionsOf = $state<string | null>(null);
  choosingTier = $state(false);
  /** The items whose details are being edited. */
  detailsOf = $state.raw<{ blobs: string[]; folders: string[] } | null>(null);

  /** The folder whose use of space is shown ("" for the container). */
  usageOf = $state<string | null>(null);

  /** The sync dialog is open. */
  syncing = $state(false);

  readonly #place: Place;
  readonly #status: Status;
  readonly #selection: Selection;

  constructor(place: Place, status: Status, selection: Selection) {
    this.#place = place;
    this.#status = status;
    this.#selection = selection;
  }

  load(accountId: string) {
    this.features = null;
    this.close();
    api.getFeatures(accountId).then(
      (f) => {
        if (accountId === this.#place.accountId) this.features = f;
      },
      () => {},
    );
  }

  close = () => {
    this.sharing = this.versionsOf = null;
    this.choosingTier = false;
    this.detailsOf = null;
    this.usageOf = null;
    this.syncing = false;
  };

  editDetails = () => {
    const { blobs, folders } = this.#selection.names;
    this.detailsOf = { blobs, folders };
  };

  detailsSaved = (r: BulkResult) => {
    this.close();
    const status = this.#status;
    status.clear();
    status.notice = `Changed ${plural(r.succeeded, "file")}${r.failed.length ? `, ${r.failed.length} failed` : ""}.`;
    if (r.failed.length) status.failures(r.failed);
    contentChanged(this.#place.accountId, this.#place.container);
  };

  /**
   * Text of an error for a dialog to show. An expired sign-in closes the
   * dialog and goes to the pane instead, which offers Sign in.
   */
  explain = (e: unknown): string | undefined => {
    const err = toError(e);
    if (err.code !== "sign_in_required") return err.message;
    this.close();
    this.#status.fail(err);
  };

  /** The tier every selected file has, when it is the same one. */
  get currentTier(): string | null {
    const { liveBlobs, folders } = this.#selection;
    const tier = liveBlobs[0]?.accessTier ?? null;
    return folders.size === 0 && liveBlobs.every((b) => b.accessTier === tier) ? tier : null;
  }

  setTier = async (tier: string) => {
    this.choosingTier = false;
    const status = this.#status;
    const { accountId, container } = this.#place;
    const { blobs, folders } = this.#selection.names;
    const leavingArchive = tier !== "Archive" && this.#selection.liveBlobs.some((b) => b.accessTier === "Archive");
    status.working = true;
    status.clear();
    try {
      const r = await api.setTier(accountId, container, blobs, folders, tier);
      const failed = r.failed.length ? `, ${r.failed.length} failed` : "";
      const wait = leavingArchive ? " Archived files stay in Archive until Azure has brought them back, which can take up to 15 hours." : "";
      status.notice = `${plural(r.succeeded, "file")} set to ${tier}${failed}.${wait}`;
      if (r.failed.length) status.failures(r.failed);
      contentChanged(accountId, container);
    } catch (e) {
      status.fail(e);
    } finally {
      status.working = false;
    }
  };
}
