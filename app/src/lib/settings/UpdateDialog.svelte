<script lang="ts">
  // Offers a newer version of the app: what is new, then download, install
  // and restart.
  import { onMount } from "svelte";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { api, toError, type UpdateInfo } from "$lib/api";
  import Dialog from "$lib/shared/Dialog.svelte";
  import { formatSize } from "$lib/shared/format";

  let { update, onclose }: { update: UpdateInfo; onclose: () => void } = $props();

  let installing = $state(false);
  let error = $state("");
  let progress = $state<{ done: number; total: number | null }>({ done: 0, total: null });
  let running = $state(0);

  const downloaded = $derived(progress.total !== null && progress.done >= progress.total);
  const releasePage = $derived(`https://github.com/davegarner/Azure-Files/releases/tag/v${update.version}`);

  onMount(() => {
    const unlisten = api.onUpdateProgress((p) => (progress = p));
    api.listTransfers().then(
      (l) => (running = l.filter((t) => t.status === "running" || t.status === "queued").length),
      () => {},
    );
    return () => {
      unlisten.then((u) => u());
    };
  });

  async function install() {
    installing = true;
    error = "";
    progress = { done: 0, total: null };
    try {
      // The app restarts when this succeeds.
      await api.installUpdate();
    } catch (e) {
      error = toError(e).message;
      installing = false;
    }
  }
</script>

<Dialog title={`Version ${update.version} is available`} onclose={() => !installing && onclose()}>
  {#if update.notes}<div class="notes">{update.notes}</div>{/if}
  <p>
    <button class="link" onclick={() => openUrl(releasePage).catch((e) => (error = String(e)))}>Read more on the releases page</button>
  </p>
  {#if installing}
    <progress max={progress.total ?? undefined} value={progress.total === null ? undefined : progress.done}
      aria-label="Downloading the update"></progress>
    <p class="muted" role="status">
      {#if downloaded}
        Installing. The app will restart by itself.
      {:else}
        Downloading{progress.total === null ? "…" : ` ${formatSize(progress.done)} of ${formatSize(progress.total)}`}
      {/if}
    </p>
  {:else}
    <p class="muted">The app closes and opens again to finish the update.</p>
    {#if running > 0}
      <p class="muted">
        {running === 1 ? "1 transfer is" : `${running} transfers are`} not finished. Uploads and downloads come back paused, so you can
        resume them. Copies between accounts start over.
      </p>
    {/if}
  {/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  {#snippet actions()}
    <button class="secondary" onclick={onclose} disabled={installing}>Later</button>
    <button onclick={install} disabled={installing}>{error ? "Try again" : "Update and restart"}</button>
  {/snippet}
</Dialog>

<style>
  .notes {
    max-height: 40vh;
    overflow-y: auto;
    white-space: pre-wrap;
    line-height: 1.45;
  }
  progress {
    width: 100%;
    accent-color: var(--accent);
  }
  .link {
    padding: 0;
    border: none;
    background: none;
    color: var(--accent);
    text-decoration: underline;
  }
</style>
