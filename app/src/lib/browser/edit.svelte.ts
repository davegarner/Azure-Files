import { api, toError, type BulkActionKind, type DeletePolicy, type RenameItem } from "$lib/api";
import { plural } from "$lib/shared/format";
import { contentChanged } from "$lib/shared/panes.svelte";
import type { Conflicts } from "./conflicts.svelte";
import type { Listing, Place } from "./listing.svelte";
import type { Selection } from "./selection.svelte";
import type { Status } from "./status.svelte";

/** Rename, new folder, delete / restore / purge and Properties, with their dialogs. */
export class Edit {
  prompt = $state<"rename" | "renameMany" | "newFolder" | null>(null);
  confirm = $state<"delete" | "purge" | null>(null);
  /** Key of the item whose Properties are shown (prefix for folders). */
  propertiesOf = $state<string | null>(null);
  policy = $state<DeletePolicy | null>(null);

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

  /** Delete policy is per account; unknown until read. */
  loadPolicy(accountId: string) {
    this.policy = null;
    api.getDeletePolicy(accountId).then(
      (p) => {
        if (accountId === this.#place.accountId) this.policy = p;
      },
      () => {},
    );
  }

  /** Why permanent delete is unavailable; empty when it is available. */
  get purgeBlockedReason(): string {
    if (!this.policy?.known) return "Couldn't read this account's soft-delete setting.";
    if (!this.policy.allowPermanentDelete) {
      return "This account doesn't allow permanent delete; Azure removes soft-deleted blobs when retention ends.";
    }
    return "";
  }

  rename = async (newName: string): Promise<string | void> => {
    const from = this.#selection.single;
    if (!from) return "Select one item to rename.";
    const { accountId, container } = this.#place;
    let plan: RenameItem[];
    try {
      plan = await api.planRename(accountId, container, from, newName);
    } catch (e) {
      return this.#promptError(e);
    }
    this.prompt = null;
    const items = await this.#conflicts.resolve(plan, "rename", (t) => t.to);
    if (items === null) return;
    const status = this.#status;
    if (items.length === 0) {
      status.notice = "Nothing renamed.";
      return;
    }
    status.working = true;
    status.clear();
    try {
      const r = await api.runRenames(accountId, container, items);
      const skipped = plan.length - items.length;
      status.notice = `Renamed ${r.succeeded} item${r.succeeded === 1 ? "" : "s"}${skipped ? `, ${skipped} skipped` : ""}${r.failed.length ? `, ${r.failed.length} failed` : ""}.`;
      if (r.failed.length) status.failures(r.failed);
      contentChanged(accountId, container);
    } catch (e) {
      status.fail(e);
    } finally {
      status.working = false;
    }
  };

  /** The selected items, in the order they are listed. */
  get selectedKeys(): string[] {
    return this.#listing.items.filter((it) => this.#selection.has(it)).map((it) => it.key);
  }

  /** Rename many items, or none if a name is taken. Returns the error for the dialog. */
  renameMany = async (names: { from: string; name: string }[]): Promise<string | void> => {
    const { accountId, container } = this.#place;
    const status = this.#status;
    status.clear();
    try {
      const r = await api.renameMany(accountId, container, names);
      this.prompt = null;
      status.notice = `Renamed ${plural(r.succeeded, "item")}${r.failed.length ? `, ${r.failed.length} failed` : ""}.`;
      if (r.failed.length) status.failures(r.failed);
      contentChanged(accountId, container);
    } catch (e) {
      return this.#promptError(e);
    }
  };

  newFolder = async (name: string): Promise<string | void> => {
    const { accountId, container } = this.#place;
    try {
      const created = await api.createFolder(accountId, container, this.#listing.prefix, name);
      this.prompt = null;
      contentChanged(accountId, container);
      await this.#listing.load(created);
    } catch (e) {
      return this.#promptError(e);
    }
  };

  /**
   * Error for the name prompt to show. An expired sign-in closes the prompt
   * and goes to the pane instead, which offers Sign in.
   */
  #promptError(e: unknown): string | void {
    const err = toError(e);
    if (err.code !== "sign_in_required") return err.message;
    this.prompt = null;
    this.#status.fail(err);
  }

  /** Run `action` on the selection; restore and purge take deleted files only. */
  async bulk(action: BulkActionKind) {
    this.confirm = null;
    const status = this.#status;
    status.working = true;
    status.clear();
    const { accountId, container } = this.#place;
    const deletedNames = new Set(this.#listing.blobs.filter((b) => b.deleted).map((b) => b.name));
    const files = [...this.#selection.files].filter((n) => action === "delete" || deletedNames.has(n));
    const dirs = [...this.#selection.folders];
    try {
      const r = await api.bulkAction(accountId, container, action, files, dirs);
      const verb = action === "delete" ? "Deleted" : action === "restore" ? "Restored" : "Processed";
      const parts = [`${verb} ${r.succeeded} item${r.succeeded === 1 ? "" : "s"}`];
      if (action === "purge") {
        parts.push(`${r.purged} version/snapshot${r.purged === 1 ? "" : "s"} purged`);
        if (r.notPurgeable.length) parts.push(`${r.notPurgeable.length} kept by Azure until retention ends`);
      }
      if (r.failed.length) {
        parts.push(`${r.failed.length} failed`);
        status.failures(r.failed);
      }
      status.notice = parts.join(", ") + ".";
      contentChanged(accountId, container);
    } catch (e) {
      status.fail(e);
    } finally {
      status.working = false;
    }
  }

  /** Soft-deleted blobs have no readable properties, so only in the live view. */
  get canShowProperties(): boolean {
    return !this.#listing.showDeleted && this.#selection.single !== null;
  }

  showProperties = () => {
    if (!this.canShowProperties) return;
    const key = (this.propertiesOf = this.#selection.single);
    if (key?.endsWith("/")) this.#listing.countFolder(key);
  };

  /** What the Properties dialog shows. */
  readonly propertiesTarget = $derived.by(() => {
    const key = this.propertiesOf;
    if (key === null) return null;
    return key.endsWith("/")
      ? { kind: "folder" as const, prefix: key, stats: this.#listing.stats[key] }
      : { kind: "file" as const, name: key };
  });
}
