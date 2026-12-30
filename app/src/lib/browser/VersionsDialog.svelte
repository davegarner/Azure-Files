<script lang="ts">
  // The versions kept of one file: save a copy of one, or restore it.
  import { save } from "@tauri-apps/plugin-dialog";
  import { onMount } from "svelte";
  import { api, type FileVersion } from "$lib/api";
  import Dialog from "$lib/shared/Dialog.svelte";
  import { formatDate, formatSize } from "$lib/shared/format";
  import { contentChanged } from "$lib/shared/panes.svelte";
  import { leaf } from "$lib/shared/paths";
  import { versionFileName } from "./versionName";

  let { accountId, container, name, explain, onclose }: {
    accountId: string;
    container: string;
    name: string;
    /** Message for a failure; undefined when it has been dealt with. */
    explain: (e: unknown) => string | undefined;
    onclose: () => void;
  } = $props();

  let versions = $state<FileVersion[] | null>(null);
  /** The version Restore was clicked on, until confirmed. */
  let asking = $state<string | null>(null);
  let busy = $state(false);
  let notice = $state("");
  let error = $state("");

  const earlier = $derived((versions ?? []).filter((v) => !v.current));
  const hasPeople = $derived((versions ?? []).some((v) => v.modifiedBy));

  async function attempt(f: () => Promise<void>) {
    busy = true;
    error = notice = "";
    try {
      await f();
    } catch (e) {
      error = explain(e) ?? "";
    } finally {
      busy = false;
    }
  }

  const load = async () => {
    versions = await api.listVersions(accountId, container, name);
  };
  onMount(() => void attempt(load));

  const saveCopy = (v: FileVersion) =>
    attempt(async () => {
      const dest = await save({ title: "Save a copy of this version", defaultPath: versionFileName(leaf(name), v.lastModifiedMs) });
      if (!dest) return;
      await api.saveVersion(accountId, container, name, v.id, v.size ?? 0, dest);
      notice = "Saving a copy; see the transfers below for progress.";
    });

  const restore = (v: FileVersion) =>
    attempt(async () => {
      asking = null;
      await api.restoreVersion(accountId, container, name, v.id);
      contentChanged(accountId, container);
      await load();
      notice = `Restored the version from ${formatDate(v.lastModifiedMs)}.`;
    });
</script>

<Dialog title={`Versions of “${leaf(name)}”`} width={660} {onclose}>
  {#if versions && earlier.length === 0}
    <p>There are no earlier versions of this file.</p>
    <p class="muted">Versions are only kept where the storage has versioning turned on, and only from then on.</p>
  {:else if versions}
    <table>
      <thead><tr><th>Modified</th><th>Size</th>{#if hasPeople}<th>By</th>{/if}<th></th></tr></thead>
      <tbody>
        {#each versions as v (v.id)}
          <tr>
            <td>{formatDate(v.lastModifiedMs)}{#if v.snapshot}<span class="muted">{" "}· snapshot</span>{/if}{#if v.accessTier === "Archive"}<span class="muted">{" "}· archived</span>{/if}</td>
            <td>{v.size === null ? "" : formatSize(v.size)}</td>
            {#if hasPeople}<td>{v.modifiedBy ?? ""}</td>{/if}
            <td class="do">
              {#if v.current}
                <span class="muted">Current</span>
              {:else if asking === v.id}
                <button disabled={busy} onclick={() => restore(v)}>Restore</button>
                <button class="secondary" onclick={() => (asking = null)}>Cancel</button>
              {:else}
                <button class="secondary" disabled={busy} onclick={() => saveCopy(v)}>Save a Copy…</button>
                <button class="secondary" disabled={busy} onclick={() => (asking = v.id)}>Restore…</button>
              {/if}
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
    {#if asking}<p>Make this version the current one? What the file holds now stays in this list.</p>{/if}
  {/if}
  {#if busy}<p class="muted">Working…</p>{/if}
  {#if notice}<p class="muted" role="status">{notice}</p>{/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  {#snippet actions()}
    <button class="secondary" onclick={onclose}>Close</button>
  {/snippet}
</Dialog>

<style>
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 0.9rem;
  }
  th {
    text-align: left;
    color: var(--muted);
    font-weight: 500;
  }
  th,
  td {
    padding: 5px 10px 5px 0;
    border-bottom: 1px solid var(--border);
  }
  .do {
    text-align: right;
    white-space: nowrap;
    padding-right: 0;
  }
</style>
