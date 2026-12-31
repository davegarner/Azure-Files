<script lang="ts">
  // A listing as tiles, with thumbnails of images. The counterpart of
  // FileTable: what a click or drag does is up to the browser.
  import type { FolderStats } from "$lib/api";
  import { formatDate, formatSize, plural } from "$lib/shared/format";
  import { leaf, parentOf } from "$lib/shared/paths";
  import type { Item, Listing } from "./listing.svelte";
  import type { Selection } from "./selection.svelte";
  import Thumbnail from "./Thumbnail.svelte";
  import type { SortKey } from "./view";

  let {
    accountId,
    container,
    listing,
    selection,
    cutKeys,
    dropOver,
    showEmpty,
    emptyText,
    onrow,
  }: {
    accountId: string;
    container: string;
    listing: Listing;
    selection: Selection;
    /** Items cut to the clipboard, shown dimmed. */
    cutKeys: Set<string>;
    /** Folder an in-app drag would drop into, if it is in this pane. */
    dropOver: string | null;
    showEmpty: boolean;
    /** What to say then. */
    emptyText: string;
    onrow: {
      press: (e: PointerEvent, it: Item) => void;
      click: (e: MouseEvent, it: Item) => void;
      dblclick: (e: MouseEvent, it: Item) => void;
      contextmenu: (e: MouseEvent, it: Item) => void;
    };
  } = $props();

  const SORTS: { key: SortKey; label: string }[] = [
    { key: "name", label: "Name" },
    { key: "size", label: "Size" },
    { key: "modified", label: "Modified" },
    { key: "type", label: "Type" },
    { key: "tier", label: "Tier" },
  ];

  let tiles = $state<HTMLElement | null>(null);

  /** Scroll an item into view. */
  export function reveal(key: string) {
    tiles?.querySelector(`[data-key="${CSS.escape(key)}"]`)?.scrollIntoView({ block: "nearest" });
  }

  /** Tiles in a row, for the arrow keys. */
  export function columns(): number {
    return tiles ? getComputedStyle(tiles).gridTemplateColumns.split(" ").length : 1;
  }

  function folderFacts(s: FolderStats | "error" | undefined): string {
    if (s === undefined) return listing.countsFolders ? "…" : "";
    if (s === "error") return "—";
    return `${s.truncated ? "≥ " : ""}${formatSize(s.bytes)} · ${plural(s.files, "file")}`;
  }
</script>

<div class="head">
  <label>
    <input type="checkbox" checked={selection.all} onchange={selection.checkAll} disabled={listing.items.length === 0} /> Select all
  </label>
  <span class="spacer"></span>
  <label>
    Sort by
    <select value={listing.sort.by} onchange={(e) => listing.sortBy(e.currentTarget.value as SortKey)}>
      {#each SORTS as s (s.key)}<option value={s.key}>{s.label}</option>{/each}
    </select>
  </label>
  <button class="secondary small" onclick={() => listing.sortBy(listing.sort.by)}
    aria-label={listing.sort.descending ? "Descending" : "Ascending"} title="Turn the order round">{listing.sort.descending ? "▼" : "▲"}</button>
</div>

<div class="tiles" bind:this={tiles} role="listbox" aria-label="Files" aria-multiselectable="true">
  {#each listing.shownFolders as f (f)}
    {@const it: Item = { kind: "folder", key: f }}
    <!-- svelte-ignore a11y_click_events_have_key_events (keys: keyboard.ts) -->
    <div class="tile" role="option" tabindex="-1" aria-selected={selection.folders.has(f)} title={f}
      class:cut={cutKeys.has(f)} class:drop-over={dropOver === f} data-key={f} data-drop-prefix={f}
      onpointerdown={(e) => onrow.press(e, it)} onclick={(e) => onrow.click(e, it)}
      ondblclick={(e) => onrow.dblclick(e, it)} oncontextmenu={(e) => onrow.contextmenu(e, it)}>
      <input type="checkbox" aria-label={`Select folder ${leaf(f)}`} checked={selection.folders.has(f)}
        onchange={() => selection.check(it)} />
      <span class="picture folder" aria-hidden="true">📁</span>
      <span class="fname">{leaf(f)}</span>
      <span class="facts">{folderFacts(listing.stats[f])}</span>
    </div>
  {/each}
  {#each listing.shownBlobs as b (b.name + (b.deleted ? "#deleted" : ""))}
    {@const it: Item = { kind: "file", key: b.name, blob: b }}
    <!-- svelte-ignore a11y_click_events_have_key_events (keys: keyboard.ts) -->
    <div class="tile" role="option" tabindex="-1" aria-selected={selection.files.has(b.name)}
      title={b.lastModifiedMs == null ? b.name : `${b.name}\n${formatDate(b.lastModifiedMs)}`}
      class:deleted={b.deleted} class:cut={!b.deleted && cutKeys.has(b.name)} data-key={b.name}
      onpointerdown={(e) => onrow.press(e, it)} onclick={(e) => onrow.click(e, it)}
      ondblclick={(e) => onrow.dblclick(e, it)} oncontextmenu={(e) => onrow.contextmenu(e, it)}>
      <input type="checkbox" aria-label={`Select ${leaf(b.name)}`} checked={selection.files.has(b.name)}
        disabled={listing.showDeleted && !b.deleted} onchange={() => selection.check(it)} />
      <span class="picture"><Thumbnail {accountId} {container} blob={b} /></span>
      <span class="fname">{leaf(b.name)}</span>
      <span class="facts">
        {#if b.deleted}
          <span class="deleted-tag">Deleted{b.remainingRetentionDays != null ? ` · ${plural(b.remainingRetentionDays, "day")} left` : ""}</span>
        {:else if listing.results}
          {parentOf(b.name) || formatSize(b.size)}
        {:else}
          {b.isDirectory ? "" : formatSize(b.size)}
        {/if}
      </span>
    </div>
  {/each}
</div>
{#if showEmpty}<p class="empty">{emptyText}</p>{/if}

<style>
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin-bottom: 8px;
    color: var(--muted);
    font-size: 0.85rem;
  }
  .head label {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .spacer {
    flex: 1;
  }
  select {
    font: inherit;
    padding: 3px 6px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg);
    color: var(--text);
  }
  .tiles {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(136px, 1fr));
    gap: 8px;
  }
  .tile {
    position: relative;
    box-sizing: border-box;
    height: 188px;
    min-width: 0;
    padding: 8px;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--panel);
    text-align: center;
    cursor: default;
    user-select: none;
    -webkit-user-select: none;
    outline: none;
    /* Tiles off screen cost nothing to lay out. */
    content-visibility: auto;
    contain-intrinsic-size: auto 188px;
  }
  .tile:hover {
    background: var(--bg);
  }
  .tile[aria-selected="true"] {
    background: color-mix(in srgb, var(--accent) 18%, var(--panel));
    border-color: var(--accent);
  }
  .tile input {
    position: absolute;
    top: 6px;
    left: 6px;
    margin: 0;
    z-index: 1;
    opacity: 0;
  }
  .tile:hover input,
  .tile input:checked,
  .tile input:focus-visible {
    opacity: 1;
  }
  .picture {
    width: 100%;
    height: 112px;
    flex: none;
  }
  .picture.folder {
    display: grid;
    place-items: center;
    font-size: 3.4rem;
  }
  .fname {
    max-width: 100%;
    font-size: 0.85rem;
    line-height: 1.25;
    overflow: hidden;
    overflow-wrap: anywhere;
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
  }
  .facts {
    max-width: 100%;
    margin-top: auto;
    font-size: 0.75rem;
    color: var(--muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tile.cut .picture,
  .tile.cut .fname {
    opacity: 0.45;
  }
  .tile.deleted .fname {
    text-decoration: line-through;
    color: var(--muted);
  }
  .deleted-tag {
    color: var(--danger);
  }
  .tile.drop-over {
    background: color-mix(in srgb, var(--accent) 22%, var(--panel));
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
  .empty {
    text-align: center;
    padding: 24px;
    color: var(--muted);
  }
</style>
