import { api, type BlobEntry, type FolderStats } from "$lib/api";
import type { PaneLocation } from "$lib/shared/panes.svelte";
import { crumbsOf } from "$lib/shared/paths";
import { folderStats } from "./folderStats";
import type { Status } from "./status.svelte";

/** The container a browser shows; read when needed, as it can change. */
export type Place = Readonly<Omit<PaneLocation, "prefix">>;

export type Item = { kind: "folder"; key: string } | { kind: "file"; key: string; blob: BlobEntry };

/** Folder totals requested at a time. */
const STATS_CONCURRENCY = 4;

/** The folder being shown: its pages of folders and files, and folder totals. */
export class Listing {
  prefix = $state("");
  folders = $state<string[]>([]);
  blobs = $state<BlobEntry[]>([]);
  nextMarker = $state<string | null>(null);
  loading = $state(false);
  showDeleted = $state(false);
  /** Per-folder totals, filled in after the listing; missing key = still counting. */
  stats = $state<Record<string, FolderStats | "error">>({});

  /** Rows in display order. */
  readonly items = $derived.by<Item[]>(() => [
    ...this.folders.map((f): Item => ({ kind: "folder", key: f })),
    ...this.blobs.map((b): Item => ({ kind: "file", key: b.name, blob: b })),
  ]);
  readonly filesBytes = $derived.by(() => this.blobs.reduce((sum, b) => (b.isDirectory || b.deleted ? sum : sum + b.size), 0));
  readonly crumbs = $derived.by(() => crumbsOf(this.prefix));

  readonly #place: Place;
  readonly #status: Status;
  readonly #on: { replaced: () => void; navigated: (prefix: string) => void };
  /** Guards against out-of-order responses when navigating quickly. */
  #requestSeq = 0;
  /** Bumped on every fresh listing so stale stats requests are dropped. */
  #statsGen = 0;
  #refreshTimer: ReturnType<typeof setTimeout> | null = null;

  /** `replaced`: other rows are shown now; `navigated`: another folder is. */
  constructor(place: Place, status: Status, on: { replaced: () => void; navigated: (prefix: string) => void }) {
    this.#place = place;
    this.#status = status;
    this.#on = on;
  }

  get parentPrefix(): string {
    return this.crumbs.at(-2)?.prefix ?? "";
  }

  /** Show `prefix`, or with `append` add the next page of it. */
  async load(prefix: string, append = false) {
    const seq = ++this.#requestSeq;
    this.loading = true;
    this.#status.error = "";
    try {
      const { accountId, container } = this.#place;
      const page = await api.listFolder(accountId, container, prefix, append ? this.nextMarker : null, this.showDeleted);
      if (seq !== this.#requestSeq) return;
      if (!append || prefix !== this.prefix) this.#on.replaced();
      if (this.prefix !== prefix) this.#on.navigated(prefix);
      this.prefix = prefix;
      this.folders = append ? [...this.folders, ...page.folders] : page.folders;
      this.blobs = append ? [...this.blobs, ...page.blobs] : page.blobs;
      this.nextMarker = page.nextMarker;
      if (!append) {
        this.#statsGen++;
        this.stats = {};
      }
      void this.#fetchStats(page.folders, this.#statsGen); // fills in while the rows are shown
    } catch (e) {
      if (seq !== this.#requestSeq) return;
      this.#status.fail(e);
    } finally {
      if (seq === this.#requestSeq) this.loading = false;
    }
  }

  refresh = () => {
    void this.load(this.prefix); // reports its own errors
  };

  /** Refresh after `ms`; calls meanwhile restart the wait. */
  refreshSoon(ms: number) {
    this.dispose();
    this.#refreshTimer = setTimeout(this.refresh, ms);
  }

  toggleDeleted = () => {
    this.showDeleted = !this.showDeleted;
    this.refresh();
  };

  dispose() {
    if (this.#refreshTimer) clearTimeout(this.#refreshTimer);
  }

  /** Count files/bytes for each folder, a few at a time; results from an older listing are dropped. */
  async #fetchStats(list: string[], gen: number) {
    const queue = [...list];
    const { accountId, container } = this.#place;
    const worker = async () => {
      for (let f = queue.shift(); f !== undefined; f = queue.shift()) {
        if (gen !== this.#statsGen) return;
        let r: FolderStats | "error";
        try {
          r = await folderStats(accountId, container, f);
        } catch {
          r = "error";
        }
        if (gen !== this.#statsGen) return;
        this.stats[f] = r;
      }
    };
    await Promise.all(Array.from({ length: Math.min(STATS_CONCURRENCY, queue.length) }, worker));
  }
}
