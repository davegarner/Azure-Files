<script lang="ts">
  // The rows of a listing. What a click or drag does is up to the browser.
  import type { FolderStats } from "$lib/api";
  import { formatDate, formatSize, plural } from "$lib/shared/format";
  import { leaf, parentOf } from "$lib/shared/paths";
  import type { Item, Listing } from "./listing.svelte";
  import type { Selection } from "./selection.svelte";
  import type { SortKey } from "./view";

  let {
    listing,
    selection,
    cutKeys,
    dropOver,
    showEmpty,
    emptyText,
    onopen,
    onrow,
  }: {
    listing: Listing;
    selection: Selection;
    /** Rows cut to the clipboard, shown dimmed. */
    cutKeys: Set<string>;
    /** Folder an in-app drag would drop into, if it is in this pane. */
    dropOver: string | null;
    showEmpty: boolean;
    /** What to say then. */
    emptyText: string;
    onopen: (prefix: string) => void;
    onrow: {
      press: (e: PointerEvent, it: Item) => void;
      click: (e: MouseEvent, it: Item) => void;
      dblclick: (e: MouseEvent, it: Item) => void;
      contextmenu: (e: MouseEvent, it: Item) => void;
    };
  } = $props();

  let table = $state<HTMLTableElement | null>(null);

  /** Scroll a row into view. This table only: another pane may show the same folder. */
  export function reveal(key: string) {
    table?.querySelector(`tr[data-key="${CSS.escape(key)}"]`)?.scrollIntoView({ block: "nearest" });
  }
</script>

{#snippet column(key: SortKey, label: string, cls: string)}
  {@const on = listing.sort.by === key}
  <th class={cls} aria-sort={on ? (listing.sort.descending ? "descending" : "ascending") : undefined}>
    <button class="sort" onclick={() => listing.sortBy(key)} title={`Sort by ${label.toLowerCase()}`}>{label}<span class="arrow"
        aria-hidden="true">{on ? (listing.sort.descending ? "▼" : "▲") : ""}</span></button>
  </th>
{/snippet}

<table bind:this={table}>
  <thead>
    <tr>
      <th class="check">
        <input type="checkbox" aria-label="Select all" checked={selection.all} onchange={selection.checkAll}
          disabled={listing.items.length === 0} />
      </th>
      {@render column("name", "Name", "name")}
      {@render column("size", "Size", "num")}
      {@render column("modified", "Modified", "col-mod")}
      {@render column("type", "Type", "col-type")}
      {@render column("tier", "Tier", "col-tier")}
    </tr>
  </thead>
  <tbody>
    {#if listing.prefix !== "" && !listing.results}
      <tr class="row folder" data-drop-prefix={listing.parentPrefix} class:drop-over={dropOver === listing.parentPrefix}>
        <td class="check"></td>
        <td class="name"><button class="link" onclick={() => onopen(listing.parentPrefix)}>⬑ ..</button></td>
        <td></td><td class="col-mod"></td><td class="col-type"></td><td class="col-tier"></td>
      </tr>
    {/if}
    {#each listing.shownFolders as f (f)}
      {@const it: Item = { kind: "folder", key: f }}
      <tr class="row folder" class:selected={selection.folders.has(f)} class:cut={cutKeys.has(f)} data-key={f}
        data-drop-prefix={f} class:drop-over={dropOver === f} onpointerdown={(e) => onrow.press(e, it)}
        onclick={(e) => onrow.click(e, it)} ondblclick={(e) => onrow.dblclick(e, it)} oncontextmenu={(e) => onrow.contextmenu(e, it)}>
        <td class="check">
          <input type="checkbox" aria-label={`Select folder ${leaf(f)}`} checked={selection.folders.has(f)}
            onchange={() => selection.check(it)} />
        </td>
        <td class="name" title={f}>📁 <span class="fname">{leaf(f)}</span></td>
        {#if listing.stats[f] === undefined}
          <td class="num muted">{listing.countsFolders ? "…" : ""}</td>
          <td class="col-mod"></td>
          <td class="muted col-type">Folder</td>
        {:else if listing.stats[f] === "error"}
          <td class="num muted" title="Couldn't read this folder's size">—</td>
          <td class="col-mod"></td>
          <td class="muted col-type">Folder</td>
        {:else}
          {@const s = listing.stats[f] as FolderStats}
          {@const more = s.truncated ? "≥ " : ""}
          <td class="num" title={s.truncated ? "Stopped counting at 100,000 files" : ""}>{more}{formatSize(s.bytes)}</td>
          <td class="col-mod">{formatDate(s.lastModifiedMs)}</td>
          <td class="muted col-type">Folder · {more}{plural(s.files, "file")}</td>
        {/if}
        <td class="col-tier"></td>
      </tr>
    {/each}
    {#each listing.shownBlobs as b (b.name + (b.deleted ? "#deleted" : ""))}
      {@const it: Item = { kind: "file", key: b.name, blob: b }}
      <tr class="row" class:selected={selection.files.has(b.name)} class:deleted={b.deleted} class:cut={!b.deleted && cutKeys.has(b.name)}
        data-key={b.name} onpointerdown={(e) => onrow.press(e, it)}
        onclick={(e) => onrow.click(e, it)} ondblclick={(e) => onrow.dblclick(e, it)} oncontextmenu={(e) => onrow.contextmenu(e, it)}>
        <td class="check">
          <input type="checkbox" aria-label={`Select ${leaf(b.name)}`} checked={selection.files.has(b.name)}
            disabled={listing.showDeleted && !b.deleted}
            onchange={() => selection.check(it)} />
        </td>
        <td class="name" title={b.name}>{b.isDirectory ? "📁" : "📄"} <span class="fname">{leaf(b.name)}</span>{#if listing.results}<span class="where">{parentOf(b.name)}</span>{/if}</td>
        <td class="num">{b.isDirectory ? "" : formatSize(b.size)}</td>
        <td class="col-mod">
          {#if b.deleted}
            <span class="deleted-tag">Deleted{b.remainingRetentionDays != null ? ` · ${b.remainingRetentionDays} day${b.remainingRetentionDays === 1 ? "" : "s"} left` : ""}</span>
          {:else}
            {formatDate(b.lastModifiedMs)}
          {/if}
        </td>
        <td class="muted col-type">{b.contentType ?? ""}</td>
        <td class="muted col-tier">{b.accessTier ?? ""}</td>
      </tr>
    {/each}
    {#if showEmpty}
      <tr><td colspan="6" class="muted empty">{emptyText}</td></tr>
    {/if}
  </tbody>
</table>

<style>
  .link {
    background: none;
    border: none;
    padding: 2px 4px;
    color: var(--accent);
    text-align: left;
  }
  .sort {
    background: none;
    border: none;
    padding: 0;
    color: inherit;
    font-weight: inherit;
  }
  .sort:hover {
    color: var(--text);
  }
  .arrow {
    display: inline-block;
    width: 1.2em;
    text-align: center;
    font-size: 0.7rem;
  }
  .where {
    margin-left: 8px;
    color: var(--muted);
    font-size: 0.8rem;
  }
  .row.deleted .fname {
    text-decoration: line-through;
    color: var(--muted);
  }
  .deleted-tag {
    color: var(--danger);
    font-size: 0.85rem;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 8px;
    overflow: hidden;
  }
  th,
  td {
    padding: 6px 10px;
    text-align: left;
    border-bottom: 1px solid var(--border);
    white-space: nowrap;
  }
  th {
    font-weight: 600;
    font-size: 0.8rem;
    color: var(--muted);
    background: var(--bg);
  }
  .check {
    width: 28px;
    padding-right: 0;
  }
  td.name {
    max-width: 420px;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .row {
    cursor: default;
    user-select: none;
    -webkit-user-select: none;
  }
  .row:hover {
    background: var(--bg);
  }
  .row.selected {
    background: color-mix(in srgb, var(--accent) 18%, transparent);
  }
  .row.cut td:not(.check) {
    opacity: 0.45;
  }
  tr.drop-over {
    background: color-mix(in srgb, var(--accent) 22%, transparent);
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
  /* Narrow panes (see Pane.svelte's container) drop the less important columns. */
  @container pane (max-width: 720px) {
    .col-type,
    .col-tier {
      display: none;
    }
  }
  @container pane (max-width: 460px) {
    .col-mod {
      display: none;
    }
  }
  .num {
    text-align: right;
  }
  .muted {
    color: var(--muted);
  }
  .empty {
    text-align: center;
    padding: 24px;
  }
</style>
