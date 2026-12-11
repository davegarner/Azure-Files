<script lang="ts">
  // Folder-style browser for one container, with upload/download. Folders
  // are virtual: blob-name prefixes split on "/".
  import { onDestroy, onMount, untrack } from "svelte";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { open } from "@tauri-apps/plugin-dialog";
  import {
    api,
    toError,
    type BlobEntry,
    type BulkActionKind,
    type CommandError,
    type DeletePolicy,
    type ConflictChoice,
    type FolderStats,
    type TransferInfo,
    type TransferItem,
    type TransferKind,
  } from "./api";
  import ConflictDialog from "./ConflictDialog.svelte";
  import DeleteDialog from "./DeleteDialog.svelte";
  import PromptDialog from "./PromptDialog.svelte";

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

  // Per-folder totals, filled in after the listing; missing key = still counting.
  let folderStats = $state<Record<string, FolderStats | "error">>({});
  // Bumped on every fresh listing so stale stats requests are dropped.
  let statsGen = 0;
  const STATS_CONCURRENCY = 4;
  const filesBytes = $derived(blobs.reduce((sum, b) => (b.isDirectory || b.deleted ? sum : sum + b.size), 0));

  // Selection: full names (blobs) and full prefixes (folders).
  let selFiles = $state<Set<string>>(new Set());
  let selFolders = $state<Set<string>>(new Set());
  const selCount = $derived(selFiles.size + selFolders.size);
  const allSelected = $derived(
    folders.length + blobs.length > 0 && selFolders.size === folders.length && selFiles.size === blobs.length,
  );

  let planning = $state(false);
  let dragging = $state(false);

  // Soft-delete support.
  let showDeleted = $state(false);
  let policy = $state<DeletePolicy | null>(null);
  let confirmMode = $state<"delete" | "purge" | null>(null);
  let working = $state(false);
  const selDeletedFiles = $derived(blobs.filter((b) => b.deleted && selFiles.has(b.name)).length);
  const purgeBlockedReason = $derived(
    !policy?.known
      ? "Couldn't read this account's soft-delete setting."
      : !policy.allowPermanentDelete
        ? "This account doesn't allow permanent delete; Azure removes soft-deleted blobs when retention ends."
        : "",
  );
  type ConflictKind = TransferKind | "rename";
  let conflict = $state<{
    name: string;
    kind: ConflictKind;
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
      const page = await api.listFolder(accountId, container, newPrefix, append ? nextMarker : null, showDeleted);
      if (seq !== requestSeq) return;
      if (!append || newPrefix !== prefix) {
        selFiles = new Set();
        selFolders = new Set();
      }
      prefix = newPrefix;
      folders = append ? [...folders, ...page.folders] : page.folders;
      blobs = append ? [...blobs, ...page.blobs] : page.blobs;
      nextMarker = page.nextMarker;
      if (!append) {
        statsGen++;
        folderStats = {};
      }
      fetchStats(page.folders, statsGen);
    } catch (e) {
      if (seq !== requestSeq) return;
      const err = toError(e);
      if (err.code === "sign_in_required") onerror(err);
      else error = err.message;
    } finally {
      if (seq === requestSeq) loading = false;
    }
  }

  /** Count files/bytes for each folder, a few at a time; results from an older listing are dropped. */
  async function fetchStats(list: string[], gen: number) {
    const queue = [...list];
    const acct = accountId;
    const cont = container;
    const worker = async () => {
      for (let f = queue.shift(); f !== undefined; f = queue.shift()) {
        if (gen !== statsGen) return;
        let r: FolderStats | "error";
        try {
          r = await api.folderStats(acct, cont, f);
        } catch {
          r = "error";
        }
        if (gen !== statsGen) return;
        folderStats[f] = r;
      }
    };
    await Promise.all(Array.from({ length: Math.min(STATS_CONCURRENCY, queue.length) }, worker));
  }

  function plural(n: number, word: string): string {
    return `${n.toLocaleString()} ${word}${n === 1 ? "" : "s"}`;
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
    // Only account/container are dependencies; load() reads other state.
    untrack(() => {
      showDeleted = false;
      load("", false);
    });
  });

  // Delete policy is per account.
  $effect(() => {
    const id = accountId;
    policy = null;
    api.getDeletePolicy(id).then(
      (p) => {
        if (id === accountId) policy = p;
      },
      () => {},
    );
  });

  // ---------- rename / new folder ----------

  let prompt = $state<"rename" | "newFolder" | null>(null);
  /** The single selected item (folder prefix or blob name), if exactly one. */
  const renameTarget = $derived(selCount === 1 ? ([...selFolders][0] ?? [...selFiles][0] ?? null) : null);

  async function doRename(newName: string): Promise<string | void> {
    const from = renameTarget;
    if (!from) return "Select one item to rename.";
    let plan;
    try {
      plan = await api.planRename(accountId, container, from, newName);
    } catch (e) {
      return toError(e).message;
    }
    prompt = null;
    const items = await resolveConflicts(plan, "rename", (t) => t.to);
    if (items === null) return;
    if (items.length === 0) {
      notice = "Nothing renamed.";
      return;
    }
    working = true;
    error = "";
    notice = "";
    try {
      const r = await api.runRenames(accountId, container, items);
      const skipped = plan.length - items.length;
      notice = `Renamed ${r.succeeded} item${r.succeeded === 1 ? "" : "s"}${skipped ? `, ${skipped} skipped` : ""}${r.failed.length ? `, ${r.failed.length} failed` : ""}.`;
      if (r.failed.length) error = r.failed.slice(0, 5).map((f) => `${f.name}: ${f.error}`).join("\n");
      refresh();
    } catch (e) {
      const err = toError(e);
      if (err.code === "sign_in_required") onerror(err);
      else error = err.message;
    } finally {
      working = false;
    }
  }

  async function doNewFolder(name: string): Promise<string | void> {
    try {
      const created = await api.createFolder(accountId, container, prefix, name);
      prompt = null;
      await load(created, false);
    } catch (e) {
      return toError(e).message;
    }
  }

  function toggleDeleted() {
    showDeleted = !showDeleted;
    load(prefix, false);
  }

  // ---------- delete / restore / purge ----------

  async function runBulk(action: BulkActionKind) {
    confirmMode = null;
    working = true;
    error = "";
    notice = "";
    const files = [...selFiles].filter((n) => action === "delete" || blobs.find((b) => b.name === n)?.deleted);
    const dirs = [...selFolders];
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
        error = r.failed
          .slice(0, 5)
          .map((f) => `${f.name}: ${f.error}`)
          .join("\n");
      }
      notice = parts.join(", ") + ".";
      refresh();
    } catch (e) {
      const err = toError(e);
      if (err.code === "sign_in_required") onerror(err);
      else error = err.message;
    } finally {
      working = false;
    }
  }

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
  async function resolveConflicts<T extends { exists: boolean }>(
    items: T[],
    kind: ConflictKind,
    nameOf: (t: T) => string,
  ): Promise<T[] | null> {
    const total = items.filter((i) => i.exists).length;
    let seen = 0;
    let applyAll: ConflictChoice | null = null;
    const out: T[] = [];
    for (const it of items) {
      if (!it.exists) {
        out.push(it);
        continue;
      }
      let choice = applyAll;
      if (!choice) {
        const r = await new Promise<{ choice: ConflictChoice; applyAll: boolean }>((resolve) => {
          conflict = {
            name: nameOf(it),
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
      const items = await resolveConflicts(planned, kind, (t) => (kind === "upload" ? t.blobName : t.localPath));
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
  {#if !showDeleted}
    <button onclick={pickFiles} disabled={planning || working}>Upload files</button>
    <button class="secondary" onclick={pickFolder} disabled={planning || working}>Upload folder</button>
    <button class="secondary" onclick={() => (prompt = "newFolder")} disabled={planning || working}>New folder</button>
    <button class="secondary" onclick={() => (prompt = "rename")} disabled={planning || working || !renameTarget}
      title={renameTarget ? "" : "Select one file or folder to rename"}>Rename</button>
    <button class="secondary" onclick={downloadSelected} disabled={planning || working || selCount === 0}>
      Download{selCount > 0 ? ` (${selCount})` : ""}
    </button>
    <button class="secondary danger-text" onclick={() => (confirmMode = "delete")} disabled={working || selCount === 0}>
      Delete{selCount > 0 ? ` (${selCount})` : ""}
    </button>
  {:else}
    <button onclick={() => runBulk("restore")} disabled={working || selDeletedFiles + selFolders.size === 0}>
      Restore{selDeletedFiles + selFolders.size > 0 ? ` (${selDeletedFiles + selFolders.size})` : ""}
    </button>
    <button class="secondary danger-text" onclick={() => (confirmMode = "purge")}
      disabled={working || !!purgeBlockedReason || selDeletedFiles + selFolders.size === 0}
      title={purgeBlockedReason}>
      Delete permanently
    </button>
    {#if purgeBlockedReason}<span class="muted small">{purgeBlockedReason}</span>{/if}
  {/if}
  <span class="spacer"></span>
  <label class="toggle-deleted" title={policy?.known && !policy.softDeleteEnabled ? "Soft delete is off for this account" : ""}>
    <input type="checkbox" checked={showDeleted} onchange={toggleDeleted} disabled={working} /> Show deleted
  </label>
</div>
{#if planning || working || notice}
  <p class="status muted">{planning ? "Preparing…" : working ? "Working…" : notice}</p>
{/if}

{#if error}
  <p class="error">{error}</p>
{/if}

<div class="summary muted">
  {#if loading}
    Loading…
  {:else}
    {plural(folders.length, "folder")} · {plural(blobs.length, "file")}{blobs.length > 0 ? ` · ${formatSize(filesBytes)}` : ""}{nextMarker
      ? " · more available"
      : ""}
  {/if}
</div>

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
          {#if folderStats[f] === undefined}
            <td class="num muted">…</td>
            <td></td>
            <td class="muted">Folder</td>
          {:else if folderStats[f] === "error"}
            <td class="num muted" title="Couldn't read this folder's size">—</td>
            <td></td>
            <td class="muted">Folder</td>
          {:else}
            {@const s = folderStats[f] as FolderStats}
            {@const more = s.truncated ? "≥ " : ""}
            <td class="num" title={s.truncated ? "Stopped counting at 100,000 files" : ""}>{more}{formatSize(s.bytes)}</td>
            <td>{s.lastModifiedMs != null ? dateFmt.format(new Date(s.lastModifiedMs)) : ""}</td>
            <td class="muted">Folder · {more}{plural(s.files, "file")}</td>
          {/if}
          <td></td>
        </tr>
      {/each}
      {#each blobs as b (b.name + (b.deleted ? "#deleted" : ""))}
        <tr class="row" class:selected={selFiles.has(b.name)} class:deleted={b.deleted}>
          <td class="check">
            <input type="checkbox" aria-label={`Select ${leaf(b.name)}`} checked={selFiles.has(b.name)}
              disabled={showDeleted && !b.deleted}
              onchange={() => (selFiles = toggle(selFiles, b.name))} />
          </td>
          <td class="name" title={b.name}>{b.isDirectory ? "📁" : "📄"} <span class="fname">{leaf(b.name)}</span></td>
          <td class="num">{b.isDirectory ? "" : formatSize(b.size)}</td>
          <td>
            {#if b.deleted}
              <span class="deleted-tag">Deleted{b.remainingRetentionDays != null ? ` · ${b.remainingRetentionDays} day${b.remainingRetentionDays === 1 ? "" : "s"} left` : ""}</span>
            {:else}
              {b.lastModifiedMs != null ? dateFmt.format(new Date(b.lastModifiedMs)) : ""}
            {/if}
          </td>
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

{#if nextMarker && !loading}
  <div class="footer">
    <button class="secondary" onclick={() => load(prefix, true)}>Load more</button>
  </div>
{/if}

{#if prompt === "rename" && renameTarget}
  <PromptDialog
    title={renameTarget.endsWith("/") ? "Rename folder" : "Rename file"}
    label="New name"
    initial={leaf(renameTarget)}
    confirmText="Rename"
    hint={renameTarget.endsWith("/")
      ? "Accounts with a hierarchical namespace rename the folder instantly. Other accounts copy every file inside to the new name, then delete the originals."
      : "Accounts with a hierarchical namespace rename instantly. Other accounts copy the file to the new name, then delete the original."}
    onsubmit={doRename}
    oncancel={() => (prompt = null)}
  />
{:else if prompt === "newFolder"}
  <PromptDialog
    title="New folder"
    label="Folder name"
    placeholder="e.g. Reports"
    confirmText="Create"
    hint={`Created in ${container}/${prefix}. Accounts without a hierarchical namespace store it as an empty .keep placeholder, because their folders only exist while they contain a blob.`}
    onsubmit={doNewFolder}
    oncancel={() => (prompt = null)}
  />
{/if}

{#if confirmMode}
  <DeleteDialog
    mode={confirmMode}
    files={confirmMode === "purge" ? selDeletedFiles : selFiles.size}
    folders={selFolders.size}
    {policy}
    onconfirm={() => runBulk(confirmMode === "purge" ? "purge" : "delete")}
    oncancel={() => (confirmMode = null)}
  />
{/if}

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
  .spacer {
    flex: 1;
  }
  .toggle-deleted {
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--muted);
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
  .row.deleted .fname {
    text-decoration: line-through;
    color: var(--muted);
  }
  .deleted-tag {
    color: var(--danger);
    font-size: 0.85rem;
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
