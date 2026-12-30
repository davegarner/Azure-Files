import type { Item, Listing } from "./listing.svelte";

function toggled(set: Set<string>, key: string): Set<string> {
  const s = new Set(set);
  if (s.has(key)) s.delete(key);
  else s.add(key);
  return s;
}

/**
 * Finder-style selection of the listed rows: click, Cmd/Ctrl-click to toggle,
 * Shift-click or Shift-arrow for a range.
 */
export class Selection {
  /** Full blob names. */
  files = $state<Set<string>>(new Set());
  /** Full folder prefixes. */
  folders = $state<Set<string>>(new Set());
  /** Where a range starts. */
  #anchor: string | null = null;
  /** The row arrows move from. */
  #cursor: string | null = null;
  readonly #listing: Listing;

  /** Selected files that are not soft-deleted. */
  readonly liveBlobs = $derived.by(() => this.#listing.blobs.filter((b) => this.files.has(b.name) && !b.deleted));
  readonly deletedCount = $derived.by(() => this.#listing.blobs.filter((b) => b.deleted && this.files.has(b.name)).length);

  constructor(listing: Listing) {
    this.#listing = listing;
  }

  get count(): number {
    return this.files.size + this.folders.size;
  }

  get all(): boolean {
    const { shownFolders, shownBlobs } = this.#listing;
    return (
      shownFolders.length + shownBlobs.length > 0 &&
      this.folders.size === shownFolders.length &&
      this.files.size === shownBlobs.length
    );
  }

  /** The one selected item (folder prefix or blob name), if exactly one. */
  get single(): string | null {
    return this.count === 1 ? ([...this.folders][0] ?? [...this.files][0] ?? null) : null;
  }

  /** Exactly one live file. */
  get isOneFile(): boolean {
    return this.liveBlobs.length === 1 && this.count === 1;
  }

  /** Something, and live items only: soft-deleted blobs can't be copied. */
  get canCopy(): boolean {
    return !this.#listing.showDeleted && this.count > 0 && this.files.size === this.liveBlobs.length;
  }

  /** A single folder (navigate) or one or more live files. */
  get canOpen(): boolean {
    if (this.#listing.showDeleted) return false;
    const oneFolder = this.folders.size === 1 && this.files.size === 0;
    const liveFiles = this.folders.size === 0 && this.liveBlobs.length > 0 && this.liveBlobs.length === this.files.size;
    return oneFolder || liveFiles;
  }

  /** The live items, as copied, dragged or duplicated. */
  get names(): { blobs: string[]; sizes: number[]; folders: string[] } {
    return { blobs: this.liveBlobs.map((b) => b.name), sizes: this.liveBlobs.map((b) => b.size), folders: [...this.folders] };
  }

  /** Live blobs can't be selected in the "Show deleted" view. */
  isSelectable = (it: Item): boolean => !(this.#listing.showDeleted && it.kind === "file" && !it.blob.deleted);

  has(it: Item): boolean {
    return it.kind === "folder" ? this.folders.has(it.key) : this.files.has(it.key);
  }

  #set(list: Item[]) {
    this.folders = new Set(list.filter((i) => i.kind === "folder").map((i) => i.key));
    this.files = new Set(list.filter((i) => i.kind === "file").map((i) => i.key));
  }

  clear = () => {
    this.#set([]);
    this.#anchor = this.#cursor = null;
  };

  /** After a refresh, which can come at any time: only rows that are gone are deselected. */
  keepListed() {
    if (this.count > 0) this.#set(this.#listing.items.filter((i) => this.has(i) && this.isSelectable(i)));
  }

  only(it: Item) {
    this.#set([it]);
    this.#anchor = this.#cursor = it.key;
  }

  /** Add or remove a row (its checkbox); ranges still start where they did. */
  check(it: Item) {
    if (it.kind === "folder") this.folders = toggled(this.folders, it.key);
    else this.files = toggled(this.files, it.key);
  }

  toggle(it: Item) {
    this.check(it);
    this.#anchor = this.#cursor = it.key;
  }

  /** The header checkbox: every row listed, or none. */
  checkAll = () => {
    this.#set(this.all ? [] : this.#listing.items);
  };

  selectAll = () => {
    this.#set(this.#listing.items.filter(this.isSelectable));
  };

  /** Select everything between the anchor and `it` (inclusive). */
  rangeTo(it: Item) {
    const items = this.#listing.items;
    const to = items.findIndex((i) => i.key === it.key);
    let from = items.findIndex((i) => i.key === this.#anchor);
    if (from < 0) from = to;
    const [a, b] = from <= to ? [from, to] : [to, from];
    this.#set(items.slice(a, b + 1).filter(this.isSelectable));
    this.#cursor = it.key;
    if (this.#anchor === null) this.#anchor = it.key;
  }

  /**
   * Arrow keys: move `delta` items (a row of a grid is several), extending the
   * range or not. Returns the item reached.
   */
  move(delta: number, extend: boolean): string | null {
    const items = this.#listing.items;
    const usable = (i: number) => i >= 0 && i < items.length && this.isSelectable(items[i]);
    const from = items.findIndex((i) => i.key === this.#cursor);
    const step = from < 0 ? Math.sign(delta) : delta;
    let to = from < 0 ? (delta > 0 ? 0 : items.length - 1) : from + delta;
    while (to >= 0 && to < items.length && !usable(to)) to += step;
    if (!usable(to)) {
      if (from < 0) return null;
      // Down into a last row that is too short: its last item.
      const last = items.length - 1;
      const row = (i: number) => Math.floor(i / Math.abs(delta));
      to = delta > 1 && row(last) > row(from) && usable(last) ? last : from;
    }
    if (extend) this.rangeTo(items[to]);
    else this.only(items[to]);
    return items[to].key;
  }
}
