<script lang="ts">
  // Folder-style browser for one container. Folders are virtual: blob-name
  // prefixes split on "/".
  import { api, toError, type BlobEntry, type CommandError } from "./api";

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
  // Guards against out-of-order responses when navigating quickly.
  let requestSeq = 0;

  const crumbs = $derived(
    prefix
      .split("/")
      .filter((s) => s !== "")
      .map((name, i, all) => ({ name, prefix: all.slice(0, i + 1).join("/") + "/" })),
  );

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

  // Reload from the root whenever the account or container changes.
  $effect(() => {
    accountId;
    container;
    load("", false);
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

{#if error}
  <p class="error">{error}</p>
{/if}

<table>
  <thead>
    <tr>
      <th class="name">Name</th>
      <th class="num">Size</th>
      <th>Modified</th>
      <th>Type</th>
      <th>Tier</th>
    </tr>
  </thead>
  <tbody>
    {#if prefix !== ""}
      <tr class="row folder" ondblclick={() => load(crumbs.length > 1 ? crumbs[crumbs.length - 2].prefix : "", false)}>
        <td class="name"><button class="link" onclick={() => load(crumbs.length > 1 ? crumbs[crumbs.length - 2].prefix : "", false)}>⬑ ..</button></td>
        <td></td><td></td><td></td><td></td>
      </tr>
    {/if}
    {#each folders as f (f)}
      <tr class="row folder">
        <td class="name"><button class="link" onclick={() => load(f, false)}>📁 {leaf(f)}</button></td>
        <td></td>
        <td></td>
        <td class="muted">Folder</td>
        <td></td>
      </tr>
    {/each}
    {#each blobs as b (b.name)}
      <tr class="row">
        <td class="name" title={b.name}>📄 {leaf(b.name)}</td>
        <td class="num">{formatSize(b.size)}</td>
        <td>{b.lastModifiedMs != null ? dateFmt.format(new Date(b.lastModifiedMs)) : ""}</td>
        <td class="muted">{b.contentType ?? ""}</td>
        <td class="muted">{b.accessTier ?? ""}</td>
      </tr>
    {/each}
    {#if !loading && folders.length === 0 && blobs.length === 0 && !error}
      <tr><td colspan="5" class="muted empty">This folder is empty.</td></tr>
    {/if}
  </tbody>
</table>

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

<style>
  .crumbs {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px;
    margin: 12px 0;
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
  td.name {
    max-width: 420px;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .row:hover {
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
