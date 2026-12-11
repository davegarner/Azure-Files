<script lang="ts">
  // Folder-style browser for one container, with upload/download. Folders
  // are virtual: blob-name prefixes split on "/".
  import { onDestroy, onMount } from "svelte";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { open } from "@tauri-apps/plugin-dialog";
  import {
    api,
    toError,
    type BlobEntry,
    type CommandError,
    type ConflictChoice,
    type TransferInfo,
    type TransferItem,
    type TransferKind,
  } from "./api";
  import ConflictDialog from "./ConflictDialog.svelte";

  let {
    accountId,
    container,
    onback,
    onerror,
  }: {
    accountId: string;
    container: string;
    onback: () => void;
    onerror: (e: CommandError) => void;
  } = $props();

  let prefix = $state("");
  let folders = $state<string[]>([]);
  let blobs = $state<BlobEntry[]>([]);
  let nextMarker = $state<string | null>(null);
  let loading = $state(false);
  let error = $state("");
  let notice = $state("");
  // Guards against out-of-order responses when navigating quickly.
  let requestSeq = 0;

  // Selection: full names (blobs) and full prefixes (folders).
  let selFiles = $state<Set<string>>(new Set());
  let selFolders = $state<Set<string>>(new Set());
  const selCount = $derived(selFiles.size + selFolders.size);
  const allSelected = $derived(
    folders.length + blobs.length > 0 && selFolders.size === folders.length && selFiles.size === blobs.length,
  );

  let planning = $state(false);
  let dragging = $state(false);
  let conflict = $state<{
    name: string;
    kind: TransferKind;
    remaining: number;
    resolve: (r: { choice: ConflictChoice; applyAll: boolean }) => void;
  } | null>(null);

  const crumbs = $derived(
    prefix
      .split("/")
      .filter((s) => s !== "")
      .map((name, i, all) => ({ name, prefix: all.slice(0, i + 1).join("/") + "/" })),
  );
  const parentPrefix = $derived(crumbs.length > 1 ? crumbs[crumbs.length - 2].prefix : "");

  function leaf(full: string): string {
    const trimmed = full.endsWith("/") ? full.slice(0, -1) : full;
    return trimmed.slice(trimmed.lastIndexOf("/") + 1);
  }

  function formatSize(n: number): string {
    if (n < 1024) return `${n} B`;
    const units = ["KB", "MB", "GB", "TB"];
    let v = n / 1024;
    let i = 0;
    while (v >= 1024 && i < units.length - 1) {
      v /= 1024;
      i++;
    }
    return `${v.toFixed(v < 10 ? 1 : 0)} ${units[i]}`;
  }

  const dateFmt = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });

  async function load(newPrefix: string, append: boolean) {
    const seq = ++requestSeq;
    loading = true;
    error = "";
    try {
      const page = await api.listFolder(accountId, container, newPrefix, append ? nextMarker : null);
      if (seq !== requestSeq) return;
      if (!append || newPrefix !== prefix) {
        selFiles = new Set();
        selFolders = new Set();
      }
      prefix = newPrefix;
      folders = append ? [...folders, ...page.folders] : page.folders;
      blobs = append ? [...blobs, ...page.blobs] : page.blobs;
      nextMarker = page.nextMarker;
    } catch (e) {
      if (seq !== requestSeq) return;
      const err = toError(e);
      if (err.code === "sign_in_required") onerror(err);
      else error = err.message;
    } finally {
      if (seq === requestSeq) loading = false;
    }
  }

  export function refresh() {
    load(prefix, false);
  }

  // Refresh (debounced) when an upload lands in the folder being viewed.
  let refreshTimer: ReturnType<typeof setTimeout> | null = null;
  export function transferCompleted(t: TransferInfo) {
    if (t.kind !== "upload" || t.accountId !== accountId || t.container !== container) return;
    const rest = t.blobName.startsWith(prefix) ? t.blobName.slice(prefix.length) : null;
    if (rest === null) return;
    if (refreshTimer) clearTimeout(refreshTimer);
    refreshTimer = setTimeout(refresh, 600);
  }

  // Reload from the root whenever the account or container changes.
  $effect(() => {
    accountId;
    container;
    load("", false);
  });

  function toggle(set: Set<string>, key: string): Set<string> {
    const s = new Set(set);
    if (s.has(key)) s.delete(key);
    else s.add(key);
    return s;
  }

  function toggleAll() {
    if (allSelected) {
      selFiles = new Set();
      selFolders = new Set();
    } else {
      selFiles = new Set(blobs.map((b) => b.name));
      selFolders = new Set(folders);
    }
  }

  // ---------- conflicts ----------

  /** Ask about each existing destination; null = user cancelled everything. */
  async function resolveConflicts(items: TransferItem[], kind: TransferKind): Promise<TransferItem[] | null> {
    const total = items.filter((i) => i.exists).length;
    let seen = 0;
    let applyAll: ConflictChoice | null = null;
    const out: TransferItem[] = [];
    for (const it of items) {
      if (!it.exists) {
        out.push(it);
        continue;
      }
      let choice = applyAll;
      if (!choice) {
        const r = await new Promise<{ choice: ConflictChoice; applyAll: boolean }>((resolve) => {
          conflict = {
            name: kind === "upload" ? it.blobName : it.localPath,
            kind,
            remaining: total - seen - 1,
            resolve,
          };
        });
        conflict = null;
        if (r.choice === "cancel") return null;
        choice = r.choice;
        if (r.applyAll) applyAll = r.choice;
      }
      seen++;
      if (choice === "overwrite") out.push(it);
    }
    return out;
  }

  async function run(kind: TransferKind, plan: () => Promise<TransferItem[]>) {
    planning = true;
    error = "";
    notice = "";
    try {
      const planned = await plan();
      if (planned.length === 0) {
        notice = kind === "upload" ? "Nothing to upload (empty folder?)." : "Nothing to download.";
        return;
      }
      const items = await resolveConflicts(planned, kind);
      if (items === null) return;
      const skipped = planned.length - items.length;
      if (items.length > 0) await api.startTransfers(kind, accountId, container, items);
      notice = `${items.length} file${items.length === 1 ? "" : "s"} queued for ${kind}${skipped ? `, ${skipped} skipped` : ""}.`;
    } catch (e) {
      const err = toError(e);
      if (err.code === "sign_in_required") onerror(err);
      else error = err.message;
    } finally {
      planning = false;
    }
  }

  // ---------- upload ----------

  function uploadPaths(paths: string[]) {
    if (paths.length === 0) return;
    const target = prefix;
    run("upload", () => api.planUpload(accountId, container, target, paths));
  }

  async function pickFiles() {
    const r = await open({ multiple: true, directory: false, title: "Upload files" });
    if (r) uploadPaths(Array.isArray(r) ? r : [r]);
  }

  async function pickFolder() {
    const r = await open({ multiple: false, directory: true, title: "Upload folder" });
    if (r) uploadPaths(Array.isArray(r) ? r : [r]);
  }

  // ---------- download ----------

  async function downloadSelected() {
    const dest = await open({ multiple: false, directory: true, title: "Download to folder" });
    if (!dest || Array.isArray(dest)) return;
    const files = blobs.filter((b) => selFiles.has(b.name)).map((b) => ({ name: b.name, size: b.size }));
    const dirs = [...selFolders];
    const current = prefix;
    run("download", () => api.planDownload(accountId, container, current, files, dirs, dest));
  }

  // ---------- drag and drop ----------

  let unlistenDrop: (() => void) | null = null;
  onMount(async () => {
    unlistenDrop = await getCurrentWebview().onDragDropEvent((e) => {
      const p = e.payload;
      if (p.type === "enter" || p.type === "over") dragging = true;
      else if (p.type === "leave") dragging = false;
      else if (p.type === "drop") {
        dragging = false;
        uploadPaths(p.paths);
      }
    });
  });
  onDestroy(() => {
    unlistenDrop?.();
    if (refreshTimer) clearTimeout(refreshTimer);
  });
</script>

<nav class="crumbs" aria-label="Path">
  <button class="link" onclick={onback}>Containers</button>
  <span class="sep">/</span>
  <button class="link" onclick={() => load("", false)} disabled={prefix === ""}>{container}</button>
  {#each crumbs as c}
    <span class="sep">/</span>
    <button class="link" onclick={() => load(c.prefix, false)} disabled={c.prefix === prefix}>{c.name}</button>
  {/each}
</nav>

<div class="actions">
  <button onclick={pickFiles} disabled={planning}>Upload files</button>
  <button class="secondary" onclick={pickFolder} disabled={planning}>Upload folder</button>
  <button class="secondary" onclick={downloadSelected} disabled={planning || selCount === 0}>
    Download{selCount > 0 ? ` (${selCount})` : ""}
  </button>
  {#if planning}<span class="muted">Preparing…</span>{/if}
  {#if notice}<span class="muted">{notice}</span>{/if}
</div>

{#if error}
  <p class="error">{error}</p>
{/if}

<div class="drop" class:dragging>
  {#if dragging}
    <div class="drop-hint">Drop to upload to <strong>{container}/{prefix}</strong></div>
  {/if}
  <table>
    <thead>
      <tr>
        <th class="check">
          <input type="checkbox" aria-label="Select all" checked={allSelected} onchange={toggleAll}
            disabled={folders.length + blobs.length === 0} />
        </th>
        <th class="name">Name</th>
        <th class="num">Size</th>
        <th>Modified</th>
        <th>Type</th>
        <th>Tier</th>
      </tr>
    </thead>
    <tbody>
      {#if prefix !== ""}
        <tr class="row folder">
          <td class="check"></td>
          <td class="name"><button class="link" onclick={() => load(parentPrefix, false)}>⬑ ..</button></td>
          <td></td><td></td><td></td><td></td>
        </tr>
      {/if}
      {#each folders as f (f)}
        <tr class="row folder" class:selected={selFolders.has(f)}>
          <td class="check">
            <input type="checkbox" aria-label={`Select folder ${leaf(f)}`} checked={selFolders.has(f)}
              onchange={() => (selFolders = toggle(selFolders, f))} />
          </td>
          <td class="name"><button class="link" onclick={() => load(f, false)}>📁 {leaf(f)}</button></td>
          <td></td>
          <td></td>
          <td class="muted">Folder</td>
          <td></td>
        </tr>
      {/each}
      {#each blobs as b (b.name)}
        <tr class="row" class:selected={selFiles.has(b.name)}>
          <td class="check">
            <input type="checkbox" aria-label={`Select ${leaf(b.name)}`} checked={selFiles.has(b.name)}
              onchange={() => (selFiles = toggle(selFiles, b.name))} />
          </td>
          <td class="name" title={b.name}>📄 {leaf(b.name)}</td>
          <td class="num">{formatSize(b.size)}</td>
          <td>{b.lastModifiedMs != null ? dateFmt.format(new Date(b.lastModifiedMs)) : ""}</td>
          <td class="muted">{b.contentType ?? ""}</td>
          <td class="muted">{b.accessTier ?? ""}</td>
        </tr>
      {/each}
      {#if !loading && folders.length === 0 && blobs.length === 0 && !error}
        <tr><td colspan="6" class="muted empty">This folder is empty. Drop files here to upload.</td></tr>
      {/if}
    </tbody>
  </table>
</div>

<div class="footer">
  {#if loading}
    <span class="muted">Loading…</span>
  {:else}
    <span class="muted">{folders.length} folder{folders.length === 1 ? "" : "s"}, {blobs.length} file{blobs.length === 1 ? "" : "s"}{nextMarker ? " (more available)" : ""}</span>
    {#if nextMarker}
      <button class="secondary" onclick={() => load(prefix, true)}>Load more</button>
    {/if}
  {/if}
</div>

{#if conflict}
  <ConflictDialog
    name={conflict.name}
    kind={conflict.kind}
    remaining={conflict.remaining}
    onchoose={(choice, applyAll) => conflict?.resolve({ choice, applyAll })}
  />
{/if}

<style>
  .crumbs {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px;
    margin: 12px 0 8px;
  }
  .sep {
    color: var(--muted);
    padding: 0 2px;
  }
  .link {
    background: none;
    border: none;
    padding: 2px 4px;
    color: var(--accent);
    text-align: left;
  }
  .link:disabled {
    color: var(--text);
    opacity: 1;
    font-weight: 600;
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin-bottom: 10px;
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
  .row:hover,
  .row.selected {
    background: var(--bg);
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
  .footer {
    display: flex;
    justify-content: space-between;
    align-items: center;
    margin-top: 8px;
  }
  .error {
    color: var(--danger);
    white-space: pre-wrap;
  }
</style>
