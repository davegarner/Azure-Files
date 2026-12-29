<script lang="ts">
  // Offers to upload a file opened from the app after it was saved.
  import { onMount } from "svelte";
  import { api, toError, type ChangedFile } from "$lib/api";
  import { formatSize } from "$lib/shared/format";

  let {
    file,
    remaining,
    ondone,
  }: {
    file: ChangedFile;
    /** Further saved files waiting after this one. */
    remaining: number;
    /** `uploaded`: an upload was queued. */
    ondone: (uploaded: boolean) => void;
  } = $props();

  let remoteChangedMs = $state<number | null>(null);
  let busy = $state(false);
  let error = $state("");
  let primary: HTMLButtonElement | undefined = $state();

  const name = $derived(file.blobName.slice(file.blobName.lastIndexOf("/") + 1));
  const dateFmt = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });

  async function upload(force: boolean) {
    busy = true;
    error = "";
    try {
      const r = await api.saveBack(file.localPath, force);
      if (r.queued) ondone(true);
      else remoteChangedMs = r.remoteChangedMs;
    } catch (e) {
      error = toError(e).message;
    } finally {
      busy = false;
    }
  }

  onMount(() => primary?.focus());
</script>

<div class="backdrop" role="presentation">
  <div class="dialog" role="alertdialog" aria-labelledby="save-title" aria-describedby="save-desc" tabindex="-1"
    onkeydown={(e) => e.key === "Escape" && !busy && ondone(false)}>
    {#if remoteChangedMs === null}
      <h2 id="save-title">Upload changes to {name}?</h2>
      <p id="save-desc">
        You saved <strong class="path">{name}</strong> ({formatSize(file.size)}), which was opened from
        <strong class="path">{file.container}/{file.blobName}</strong>. Uploading replaces the blob in Azure.
      </p>
    {:else}
      <h2 id="save-title">{name} was changed in Azure</h2>
      <p id="save-desc">
        Someone changed <strong class="path">{file.container}/{file.blobName}</strong> on
        {dateFmt.format(new Date(remoteChangedMs))}, after you opened it. Uploading your copy replaces their version.
      </p>
    {/if}
    {#if remaining > 0}<p class="muted">{remaining} more saved file{remaining === 1 ? "" : "s"} after this one.</p>{/if}
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    <div class="actions">
      <button class="secondary" onclick={() => ondone(false)} disabled={busy}>Not now</button>
      {#if remoteChangedMs === null}
        <button bind:this={primary} onclick={() => upload(false)} disabled={busy}>{busy ? "Checking…" : "Upload"}</button>
      {:else}
        <button class="danger" onclick={() => upload(true)} disabled={busy}>Replace with my copy</button>
      {/if}
    </div>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgb(0 0 0 / 35%);
    display: grid;
    place-items: center;
    z-index: 30;
  }
  .dialog {
    width: min(480px, calc(100vw - 32px));
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 20px;
    box-shadow: 0 12px 40px rgb(0 0 0 / 25%);
    outline: none;
  }
  h2 {
    margin: 0 0 8px;
    font-size: 1.1rem;
    word-break: break-all;
  }
  p {
    margin: 0 0 8px;
  }
  .path {
    word-break: break-all;
  }
  .muted {
    color: var(--muted);
    font-size: 0.9rem;
  }
  .error {
    color: var(--danger);
    white-space: pre-wrap;
    font-size: 0.9rem;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 12px;
  }
</style>
