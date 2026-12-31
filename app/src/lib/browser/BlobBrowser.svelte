<script lang="ts">
  // Folder-style browser for one container, with upload/download. Folders
  // are virtual: blob-name prefixes split on "/". This file is the view; what
  // it shows and does is in browser.svelte.ts and the parts it connects.
  import { onDestroy, onMount, untrack } from "svelte";
  import type { TransferInfo } from "$lib/api";
  import type { Commands } from "$lib/shared/commands";
  import { formatSize, plural } from "$lib/shared/format";
  import { isLocal } from "$lib/shared/local";
  import { ContextMenu } from "$lib/shared/nativeMenu";
  import { leaf } from "$lib/shared/paths";
  import { isFavourite, toggleFavourite } from "$lib/shared/places.svelte";
  import { isMac } from "$lib/shared/platform";
  import PromptDialog from "$lib/shared/PromptDialog.svelte";
  import Breadcrumbs from "./Breadcrumbs.svelte";
  import { Browser, type BrowserProps } from "./browser.svelte";
  import { browserCommands } from "./commands";
  import CompareDialog from "./CompareDialog.svelte";
  import SyncDialog from "./SyncDialog.svelte";
  import ConflictDialog from "./ConflictDialog.svelte";
  import DeleteDialog from "./DeleteDialog.svelte";
  import DetailsDialog from "./DetailsDialog.svelte";
  import FileTable from "./FileTable.svelte";
  import FindBar from "./FindBar.svelte";
  import GridView from "./GridView.svelte";
  import { handleKey, type ItemView } from "./keyboard";
  import type { Item } from "./listing.svelte";
  import { backgroundMenu, selectionMenu } from "./menu";
  import PropertiesDialog from "./PropertiesDialog.svelte";
  import RenameManyDialog from "./RenameManyDialog.svelte";
  import ShareDialog from "./ShareDialog.svelte";
  import TierDialog from "./TierDialog.svelte";
  import UsageDialog from "./UsageDialog.svelte";
  import VersionsDialog from "./VersionsDialog.svelte";
  import { setGrid, showsGrid } from "./viewMode.svelte";

  const props: BrowserProps = $props();
  // The object is live: the browser reads each prop when it needs it.
  const browser = untrack(() => new Browser(props));
  const { status, listing, selection, search, conflicts, edit, extras, fileDrag, rowDrag } = browser;
  const menu = new ContextMenu();
  let view = $state<ItemView | null>(null);
  let findBar = $state<ReturnType<typeof FindBar> | null>(null);

  export function refresh() {
    listing.refresh();
  }

  export function transferCompleted(t: TransferInfo) {
    browser.transferCompleted(t);
  }

  /** Go to another folder of this container. */
  export function openFolder(prefix: string) {
    open(prefix);
  }

  /** The file to show in the preview pane. */
  export function previewTarget() {
    return browser.previewTarget;
  }

  const here = $derived({ accountId: props.accountId, container: props.container, prefix: listing.prefix });

  /** What the top button bar can do in this pane now (same rules as the menus). */
  export function commands(): Commands {
    return browserCommands(browser);
  }

  // Props are getters over a bigger object (the pane's state, which also
  // holds the folder); deriveds only change when the value does, so
  // navigating doesn't re-run these effects.
  const accountKey = $derived(props.accountId);
  const containerKey = $derived(props.container);

  // Reload from the root whenever the account or container changes (the
  // first load opens the restored folder).
  let firstLoad = true;
  $effect(() => {
    accountKey;
    containerKey;
    // Only account/container are dependencies; load() reads other state.
    untrack(() => {
      listing.showDeleted = false;
      open(firstLoad ? props.initialPrefix : "");
      firstLoad = false;
    });
  });
  $effect(() => edit.loadPolicy(accountKey));
  $effect(() => extras.load(accountKey));

  onMount(() => browser.connect());
  onDestroy(() => {
    browser.dispose();
    menu.dispose();
  });

  function open(prefix: string) {
    void listing.load(prefix); // reports its own errors
  }

  /** The event is for a checkbox or link inside the row, not the row. */
  const onControl = (e: MouseEvent) => (e.target as HTMLElement).closest("input, button") !== null;

  const grid = $derived(showsGrid(props.paneKey));

  const onrow = {
    press: (e: PointerEvent, it: Item) => rowDrag.press(e, it),
    click(e: MouseEvent, it: Item) {
      if (rowDrag.suppressClick || onControl(e) || !selection.isSelectable(it)) return;
      if (e.shiftKey) selection.rangeTo(it);
      else if (isMac ? e.metaKey : e.ctrlKey) selection.toggle(it);
      else selection.only(it);
    },
    dblclick(e: MouseEvent, it: Item) {
      if (onControl(e)) return;
      if (it.kind === "folder") open(it.key);
      else if (!it.blob.deleted) void browser.open.files([it.blob]); // reports its own errors
    },
    contextmenu(e: MouseEvent, it: Item) {
      e.preventDefault();
      e.stopPropagation();
      if (!selection.isSelectable(it)) return;
      // Like Finder/Explorer: right-clicking outside the selection selects that row.
      if (!selection.has(it)) selection.only(it);
      void menu.show(selectionMenu(browser));
    },
  };

  /** What the list and the grid have in common. */
  const shown = $derived({
    listing,
    selection,
    onrow,
    cutKeys: browser.copy.cutKeys,
    dropOver: rowDrag.over,
    showEmpty: !listing.loading && !listing.loadingRest && !search.running && listing.items.length === 0 && !status.error,
    emptyText: listing.results
      ? "No files with that name."
      : listing.filter.trim()
        ? "Nothing here matches the filter."
        : isLocal(props.accountId)
          ? "Nothing to show here. Hidden files are left out."
          : "This folder is empty. Drop files here to upload.",
  });

  function backgroundContextMenu(e: MouseEvent) {
    e.preventDefault();
    selection.clear();
    void menu.show(backgroundMenu(browser));
  }
</script>

<svelte:window onkeydown={(e) => handleKey(e, browser, view, () => findBar?.focus())}
  onkeyup={(e) => rowDrag.active && rowDrag.track(e)} onpointermove={rowDrag.move} onpointerup={rowDrag.release} />

<Breadcrumbs top={isLocal(props.accountId) ? (isMac ? "This Mac" : "This PC") : "Containers"} container={props.container} prefix={listing.prefix} crumbs={listing.crumbs} dropOver={rowDrag.over}
  favourite={isFavourite(here)} onback={props.onback} onopen={open} onfavourite={() => toggleFavourite(here)} />

<div class="actions">
  <FindBar bind:this={findBar} container={props.container} {listing} {search} onclose={browser.closeSearch} />
  {#if listing.showDeleted && edit.purgeBlockedReason}<span class="muted small">{edit.purgeBlockedReason}</span>{/if}
  <span class="spacer"></span>
  {#if !isLocal(props.accountId)}
  <label class="toggle-deleted" title={edit.policy?.recycleBin ? "Deleted items are in the recycle bin on the web" : edit.policy?.known && !edit.policy.softDeleteEnabled ? "Soft delete is off for this account" : ""}>
    <input type="checkbox" checked={listing.showDeleted} onchange={listing.toggleDeleted} disabled={status.working || listing.results} /> Show deleted
  </label>
  {/if}
  <div class="views" role="group" aria-label="View">
    <button class="secondary small" aria-pressed={!grid} title="Show as a list" onclick={() => setGrid(props.paneKey, false)}>List</button>
    <button class="secondary small" aria-pressed={grid} title="Show as a grid, with thumbnails of images"
      onclick={() => setGrid(props.paneKey, true)}>Grid</button>
  </div>
</div>
{#if status.busy || status.notice}
  <p class="status muted">{status.planning ? "Preparing…" : status.working ? "Working…" : status.notice}</p>
{/if}

{#if status.error}
  <p class="error">{status.error}</p>
{/if}

<div class="summary muted">
  {#if listing.results}
    {plural(listing.blobs.length, "file")} · {formatSize(listing.filesBytes)}
  {:else if listing.loading}
    Loading…
  {:else}
    {plural(listing.shownFolders.length, "folder")} · {plural(listing.shownBlobs.length, "file")}{listing.shownBlobs.length > 0 ? ` · ${formatSize(listing.filesBytes)}` : ""}{listing.filter.trim() ? ` match, of ${(listing.folders.length + listing.blobs.length).toLocaleString()}` : ""}{listing.loadingRest
      ? " · loading the rest…"
      : listing.nextMarker
        ? listing.filter.trim() || listing.sort.by !== "name" || listing.sort.descending
          ? " · covers only the items loaded so far"
          : " · more available"
        : ""}
  {/if}
</div>

<div class="drop" class:dragging={fileDrag.over} class:drop-over={rowDrag.over === listing.prefix} role="presentation"
  oncontextmenu={backgroundContextMenu} data-drop-prefix={listing.prefix}>
  {#if fileDrag.over}
    <div class="drop-hint">Drop to upload to <strong>{props.container}/{fileDrag.target ?? listing.prefix}</strong></div>
  {/if}
  {#if grid}
    <GridView bind:this={view} accountId={props.accountId} container={props.container} {...shown} />
  {:else}
    <FileTable bind:this={view} onopen={open} {...shown} />
  {/if}
</div>

{#if listing.nextMarker && !listing.loading && !listing.loadingRest}
  <div class="footer">
    <button class="secondary" onclick={() => listing.load(listing.prefix, true)}>Load more</button>
  </div>
{/if}

{#if edit.prompt === "rename" && selection.single}
  <PromptDialog
    title={selection.single.endsWith("/") ? "Rename folder" : "Rename file"}
    label="New name"
    initial={leaf(selection.single)}
    confirmText="Rename"
    hint={selection.single.endsWith("/")
      ? "Accounts with a hierarchical namespace rename the folder instantly. Other accounts copy every file inside to the new name, then delete the originals."
      : "Accounts with a hierarchical namespace rename instantly. Other accounts copy the file to the new name, then delete the original."}
    onsubmit={edit.rename}
    oncancel={() => (edit.prompt = null)}
  />
{:else if edit.prompt === "renameMany"}
  <RenameManyDialog keys={edit.selectedKeys} onsubmit={edit.renameMany} onclose={() => (edit.prompt = null)} />
{:else if edit.prompt === "newFolder"}
  <PromptDialog
    title="New folder"
    label="Folder name"
    placeholder="e.g. Reports"
    confirmText="Create"
    hint={`Created in ${props.container}/${listing.prefix}. Accounts without a hierarchical namespace store it as an empty .keep placeholder, because their folders only exist while they contain a blob.`}
    onsubmit={edit.newFolder}
    oncancel={() => (edit.prompt = null)}
  />
{/if}

{#if edit.confirm}
  <DeleteDialog
    mode={edit.confirm}
    files={edit.confirm === "purge" ? selection.deletedCount : selection.files.size}
    folders={selection.folders.size}
    policy={edit.policy}
    onconfirm={() => edit.bulk(edit.confirm === "purge" ? "purge" : "delete")}
    oncancel={() => (edit.confirm = null)}
  />
{/if}

{#if edit.propertiesTarget}
  <PropertiesDialog accountId={props.accountId} container={props.container} target={edit.propertiesTarget} onclose={() => (edit.propertiesOf = null)}
    onedit={extras.features?.details && edit.propertiesTarget.kind === "file"
      ? () => {
          edit.propertiesOf = null;
          extras.editDetails();
        }
      : undefined} />
{/if}

{#if extras.sharing && extras.features?.shareLinks}
  <ShareDialog accountId={props.accountId} container={props.container} name={extras.sharing} rules={extras.features.shareLinks}
    explain={extras.explain} onclose={extras.close} />
{:else if extras.versionsOf}
  <VersionsDialog accountId={props.accountId} container={props.container} name={extras.versionsOf} explain={extras.explain}
    onclose={extras.close} />
{:else if extras.detailsOf && extras.features?.details}
  <DetailsDialog accountId={props.accountId} container={props.container} {...extras.detailsOf} hint={extras.features.details.hint}
    explain={extras.explain} onsaved={extras.detailsSaved} onclose={extras.close} />
{:else if extras.choosingTier && extras.features}
  <TierDialog tiers={extras.features.tiers} files={selection.liveBlobs.length} folders={selection.folders.size}
    current={extras.currentTier} onconfirm={extras.setTier} onclose={extras.close} />
{/if}

{#if extras.usageOf !== null}
  <UsageDialog accountId={props.accountId} container={props.container} prefix={extras.usageOf} explain={extras.explain}
    onopen={(prefix) => {
      extras.close();
      open(prefix);
    }} onclose={extras.close} />
{/if}

{#if extras.syncing}
  <SyncDialog here={{ accountId: props.accountId, container: props.container, prefix: listing.prefix }} onclose={extras.close} />
{/if}

{#if browser.copy.comparing}
  <CompareDialog {...browser.copy.comparing} onclose={() => (browser.copy.comparing = null)} />
{/if}

{#if conflicts.current}
  <ConflictDialog
    name={conflicts.current.name}
    kind={conflicts.current.kind}
    remaining={conflicts.current.remaining}
    onchoose={(choice, applyAll) => conflicts.current?.resolve({ choice, applyAll })}
  />
{/if}

<style>
  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin-bottom: 10px;
  }
  .spacer {
    flex: 1;
  }
  .toggle-deleted {
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--muted);
  }
  .views {
    display: flex;
  }
  .views button:first-child {
    border-radius: 6px 0 0 6px;
  }
  .views button:last-child {
    border-radius: 0 6px 6px 0;
    border-left: none;
  }
  .views button[aria-pressed="true"] {
    background: color-mix(in srgb, var(--accent) 18%, transparent);
  }
  .status {
    margin: -4px 0 8px;
    white-space: pre-wrap;
  }
  .small {
    font-size: 0.8rem;
  }
  :global(button.danger-text) {
    color: var(--danger);
  }
  .drop {
    position: relative;
    border-radius: 8px;
  }
  .drop.dragging {
    outline: 2px dashed var(--accent);
    outline-offset: 2px;
  }
  .drop-hint {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    background: color-mix(in srgb, var(--panel) 85%, transparent);
    z-index: 1;
    border-radius: 8px;
    pointer-events: none;
  }
  .drop.drop-over {
    outline: 2px dashed var(--accent);
    outline-offset: 2px;
  }
  .muted {
    color: var(--muted);
  }
  .summary {
    margin: 0 0 6px;
    font-size: 0.85rem;
  }
  .footer {
    display: flex;
    justify-content: center;
    align-items: center;
    margin-top: 8px;
  }
  .error {
    color: var(--danger);
    white-space: pre-wrap;
  }
</style>
