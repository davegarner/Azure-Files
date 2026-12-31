import { api, type BlobEntry, type FolderStats } from "$lib/api";
import { isLocal } from "$lib/shared/local";
import type { PaneLocation } from "$lib/shared/panes.svelte";
import { crumbsOf } from "$lib/shared/paths";
import { folderStats } from "./folderStats";
import type { Status } from "./status.svelte";
import { DEFAULT_SORT, filterByName, isDefaultSort, nextSort, sortBlobs, sortFolders, type Sort, type SortKey } from "./view";

/** The container a browser shows; read when needed, as it can change. */
export type Place = Readonly<Omit<PaneLocation, "prefix">>;

export type Item = { kind: "folder"; key: string } | { kind: "file"; key: string; blob: BlobEntry };

export interface ListingEvents {
  /** Other rows are shown now, or fewer. */
  replaced: () => void;
  /** The same folder was read again; some rows may be gone. */
  reread: () => void;
  /** Another folder is shown. */
  navigated: (prefix: string) => void;
  /** A folder was loaded (its first page). */
  loaded: () => void;
  /** Refresh was asked for while search results are shown. */
  refreshResults: () => void;
}

/** Folder totals requested at a time. */
const STATS_CONCURRENCY = 4;
/** Rows to fetch by itself so that a filter or sort covers the folder; "Load more" goes on. */
const AUTO_LOAD_ROWS = 10_000;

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

  sort = $state<Sort>(DEFAULT_SORT);
  /** Show only names containing this. */
  filter = $state("");
  /** Fetching the other pages for a filter or sort. */
  loadingRest = $state(false);
  /** The rows are search results from anywhere below `prefix`. */
  results = $state(false);

  /** What passes the filter, in display order. */
  readonly shownFolders = $derived.by(() => sortFolders(filterByName(this.folders, this.filter, (f) => f), this.sort, this.stats));
  readonly shownBlobs = $derived.by(() => sortBlobs(filterByName(this.blobs, this.filter, (b) => b.name), this.sort));
  /** Rows in display order. */
  readonly items = $derived.by<Item[]>(() => [
    ...this.shownFolders.map((f): Item => ({ kind: "folder", key: f })),
    ...this.shownBlobs.map((b): Item => ({ kind: "file", key: b.name, blob: b })),
  ]);
  readonly filesBytes = $derived.by(() => this.shownBlobs.reduce((sum, b) => (b.isDirectory || b.deleted ? sum : sum + b.size), 0));
  readonly crumbs = $derived.by(() => crumbsOf(this.prefix));

  readonly #place: Place;
  readonly #status: Status;
  readonly #on: ListingEvents;
  /** Guards against out-of-order responses when navigating quickly. */
  #requestSeq = 0;
  /** Bumped on every fresh listing so stale stats requests are dropped. */
  #statsGen = 0;
  #refreshTimer: ReturnType<typeof setTimeout> | null = null;

  constructor(place: Place, status: Status, on: ListingEvents) {
    this.#place = place;
    this.#status = status;
    this.#on = on;
  }

  /**
   * Folder totals come by themselves. Not on this computer: walking through
   * everything below Home is slow, and macOS would ask for access to each
   * protected folder in it.
   */
  get countsFolders(): boolean {
    return !isLocal(this.#place.accountId);
  }

  /** Count one folder that is not counted by itself. */
  countFolder(prefix: string) {
    if (!this.countsFolders && this.stats[prefix] === undefined) void this.#countFolders([prefix], this.#statsGen);
  }

  get parentPrefix(): string {
    return this.crumbs.at(-2)?.prefix ?? "";
  }

  /** Show `prefix`, or with `append` add the next page of it. */
  async load(prefix: string, append = false) {
    const seq = ++this.#requestSeq;
    this.loading = true;
    this.loadingRest = false;
    this.#status.error = "";
    try {
      const { accountId, container } = this.#place;
      const page = await api.listFolder(accountId, container, prefix, append ? this.nextMarker : null, this.showDeleted);
      if (seq !== this.#requestSeq) return;
      const again = !append && prefix === this.prefix && !this.results;
      if (!again && (!append || prefix !== this.prefix)) this.#on.replaced();
      if (this.prefix !== prefix) {
        this.filter = "";
        this.#on.navigated(prefix);
      }
      this.prefix = prefix;
      this.results = false;
      this.folders = append ? [...this.folders, ...page.folders] : page.folders;
      this.blobs = append ? [...this.blobs, ...page.blobs] : page.blobs;
      this.nextMarker = page.nextMarker;
      if (again) this.#on.reread();
      if (!append) {
        this.#statsGen++;
        this.stats = {};
        this.#on.loaded();
      }
      void this.#fetchStats(page.folders, this.#statsGen); // fills in while the rows are shown
    } catch (e) {
      if (seq !== this.#requestSeq) return;
      this.#status.fail(e);
    } finally {
      if (seq === this.#requestSeq) this.loading = false;
    }
    // Unless it failed or something newer was asked for.
    if (!append && seq === this.#requestSeq && this.#status.error === "") void this.#loadRest(); // reports its own errors
  }

  /** A filter or sort says nothing about a folder until all of it is here. */
  async #loadRest() {
    const wanted = this.filter.trim() !== "" || !isDefaultSort(this.sort);
    if (!wanted || this.results || this.loadingRest || this.loading || this.nextMarker === null) return;
    const seq = this.#requestSeq;
    const { accountId, container } = this.#place;
    const folders: string[] = [];
    const blobs: BlobEntry[] = [];
    let marker: string | null = this.nextMarker;
    this.loadingRest = true;
    try {
      while (marker !== null && this.folders.length + this.blobs.length + folders.length + blobs.length < AUTO_LOAD_ROWS) {
        const page = await api.listFolder(accountId, container, this.prefix, marker, this.showDeleted);
        if (seq !== this.#requestSeq) return;
        folders.push(...page.folders);
        blobs.push(...page.blobs);
        marker = page.nextMarker;
      }
    } catch (e) {
      if (seq !== this.#requestSeq) return;
      this.#status.fail(e);
    }
    // All at once: sorting and drawing after every page would be slow.
    this.folders = [...this.folders, ...folders];
    this.blobs = [...this.blobs, ...blobs];
    this.nextMarker = marker;
    this.loadingRest = false;
    void this.#fetchStats(folders, this.#statsGen);
  }

  setFilter(text: string) {
    this.filter = text;
    // Rows that are no longer visible must not stay selected (and be deleted).
    this.#on.replaced();
    void this.#loadRest(); // reports its own errors
  }

  sortBy(key: SortKey) {
    this.sort = nextSort(this.sort, key);
    void this.#loadRest();
  }

  /** Show search results in place of the folder, until the next `load`. */
  showResults(blobs: BlobEntry[]) {
    this.#requestSeq++; // drop a listing on its way
    this.#statsGen++;
    this.loading = this.loadingRest = false;
    this.#on.replaced();
    this.filter = "";
    this.results = true;
    this.folders = [];
    this.stats = {};
    this.blobs = blobs;
    this.nextMarker = null;
  }

  addResults(blobs: BlobEntry[]) {
    this.blobs = [...this.blobs, ...blobs];
  }

  refresh = () => {
    if (this.results) this.#on.refreshResults();
    else void this.load(this.prefix); // reports its own errors
  };

  /** Refresh after `ms`; calls meanwhile restart the wait. */
  refreshSoon(ms: number) {
    this.dispose();
    this.#refreshTimer = setTimeout(this.refresh, ms);
  }

  toggleDeleted = () => {
    this.showDeleted = !this.showDeleted;
    this.#on.replaced();
    this.refresh();
  };

  dispose() {
    if (this.#refreshTimer) clearTimeout(this.#refreshTimer);
  }

  /** Count files/bytes for each folder, a few at a time; results from an older listing are dropped. */
  async #fetchStats(list: string[], gen: number) {
    if (this.countsFolders) await this.#countFolders(list, gen);
  }

  async #countFolders(list: string[], gen: number) {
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
