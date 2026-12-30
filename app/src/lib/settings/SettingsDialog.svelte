<script lang="ts">
  // App settings: where opened files are cached, transfers, and updates of the app.
  import { onMount } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import { api, toError, type Settings, type UpdateInfo } from "$lib/api";
  import { formatSize } from "$lib/shared/format";

  let { onclose, onupdate }: { onclose: () => void; onupdate: (u: UpdateInfo) => void } = $props();

  let settings = $state<Settings | null>(null);
  let error = $state("");
  let notice = $state("");
  let busy = $state(false);
  let closeBtn: HTMLButtonElement | undefined = $state();

  async function act(f: () => Promise<Settings>, done: string) {
    busy = true;
    error = "";
    notice = "";
    try {
      settings = await f();
      notice = done;
    } catch (e) {
      error = toError(e).message;
    } finally {
      busy = false;
    }
  }

  async function choose() {
    const dir = await open({
      directory: true,
      multiple: false,
      title: "Folder for opened files",
      defaultPath: settings?.customCacheDir ?? undefined,
    });
    if (!dir || Array.isArray(dir)) return;
    await act(() => api.setCacheDir(dir), "Cache folder changed. Files cached in the old location were left there.");
  }

  // As the transfer list counts them.
  const MB = 1024 * 1024;
  const inMB = (limit: number | null) => (limit === null ? "" : String(Math.round((limit / MB) * 100) / 100));

  /** `which` limit was typed; empty = none. */
  async function setLimit(which: "upload" | "download", box: HTMLInputElement) {
    if (!settings) return;
    const mb = box.valueAsNumber;
    // Something that is not a number also reads as empty.
    if (box.validity.badInput || (box.value !== "" && !(mb >= 0.1))) {
      notice = "";
      error = "Enter a speed of at least 0.1 MB/s, or leave it empty for no limit.";
      return;
    }
    const limits = { upload: settings.uploadLimit, download: settings.downloadLimit };
    limits[which] = box.value === "" ? null : Math.round(mb * MB);
    await act(
      () => api.setSpeedLimits(limits.upload, limits.download),
      limits[which] === null ? `No limit on ${which}s.` : `All ${which}s together keep to ${mb} MB/s.`,
    );
  }

  async function checkNow() {
    busy = true;
    error = "";
    notice = "";
    try {
      const found = await api.checkForUpdate(false);
      if (found) onupdate(found);
      else notice = "You have the newest version for this computer.";
    } catch (e) {
      error = toError(e).message;
    } finally {
      busy = false;
    }
  }

  onMount(() => {
    closeBtn?.focus();
    api.getSettings().then(
      (s) => (settings = s),
      (e) => (error = toError(e).message),
    );
  });
</script>

<div class="backdrop" role="presentation" onclick={(e) => e.target === e.currentTarget && !busy && onclose()}>
  <div class="dialog" role="dialog" aria-labelledby="settings-title" tabindex="-1"
    onkeydown={(e) => e.key === "Escape" && !busy && onclose()}>
    <h2 id="settings-title">Settings</h2>

    <section>
      <h3>Opened files</h3>
      <p class="hint">
        Double-clicking a file downloads it to this folder, then opens it in its default app. When you save
        it, the app asks whether to upload the change back to Azure.
      </p>
      {#if settings}
        <div class="path" title={settings.cacheRoot}>{settings.cacheRoot}</div>
        <p class="hint">
          {settings.customCacheDir ? "Custom folder" : "System cache folder (default)"} · {formatSize(settings.cacheBytes)} used
        </p>
        <div class="row">
          <button class="secondary" onclick={choose} disabled={busy}>Choose folder…</button>
          {#if settings.customCacheDir}
            <button class="secondary" onclick={() => act(() => api.setCacheDir(null), "Using the system cache folder again.")}
              disabled={busy}>Use default</button>
          {/if}
          <span class="spacer"></span>
          <button class="secondary danger-text" onclick={() => act(api.clearCache, "Cache cleared.")}
            disabled={busy || settings.cacheBytes === 0}>Clear cache</button>
        </div>
        {#if settings.customCacheDir}
          <p class="hint">Files go in an “Azure Blob Client” subfolder, so Clear cache never touches anything else in the folder you chose.</p>
        {/if}
      {:else if !error}
        <p class="hint">Loading…</p>
      {/if}
    </section>

    <section>
      <h3>Transfers</h3>
      {#if settings}
        <div class="row">
          <label>Upload limit <input type="number" min="0.1" step="any" placeholder="none" value={inMB(settings.uploadLimit)}
              disabled={busy} onchange={(e) => setLimit("upload", e.currentTarget)} /> MB/s</label>
          <label>Download limit <input type="number" min="0.1" step="any" placeholder="none" value={inMB(settings.downloadLimit)}
              disabled={busy} onchange={(e) => setLimit("download", e.currentTarget)} /> MB/s</label>
        </div>
        <p class="hint">For all transfers together, also those already running. Copies inside one account don't pass through this computer, so they are not limited.</p>
        <label class="check">
          <input type="checkbox" checked={settings.notifyWhenDone} disabled={busy}
            onchange={(e) => {
              const on = e.currentTarget.checked;
              act(() => api.setNotifyWhenDone(on), on ? "You will be told when transfers finish." : "No notifications.");
            }} />
          Notify me when transfers finish
        </label>
        <p class="hint">Only when they took more than 10 seconds and the app is not in front.</p>
      {/if}
    </section>

    <section>
      <h3>Updates</h3>
      {#if settings}
        <label class="check">
          <input type="checkbox" checked={settings.checkUpdates} disabled={busy}
            onchange={(e) => {
              const on = e.currentTarget.checked;
              act(() => api.setCheckUpdates(on), on ? "The app will check for updates." : "The app won't check for updates by itself.");
            }} />
          Check for updates automatically
        </label>
        <p class="hint">Looks on GitHub when the app starts, and once a day while it runs. Nothing is installed until you say so.</p>
      {/if}
      <div class="row">
        <button class="secondary" onclick={checkNow} disabled={busy}>Check now</button>
      </div>
    </section>

    {#if notice}<p class="hint">{notice}</p>{/if}
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    <div class="actions">
      <button bind:this={closeBtn} onclick={onclose} disabled={busy}>Done</button>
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
    z-index: 20;
  }
  .dialog {
    width: min(560px, calc(100vw - 32px));
    max-height: calc(100vh - 64px);
    overflow-y: auto;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 20px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    box-shadow: 0 12px 40px rgb(0 0 0 / 25%);
    outline: none;
  }
  h2 {
    margin: 0;
    font-size: 1.1rem;
  }
  h3 {
    margin: 0 0 4px;
    font-size: 0.95rem;
  }
  section {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .hint {
    margin: 0;
    color: var(--muted);
    font-size: 0.85rem;
  }
  .path {
    font-family: ui-monospace, Menlo, Consolas, monospace;
    font-size: 0.85rem;
    padding: 6px 8px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg);
    overflow-x: auto;
    white-space: nowrap;
    user-select: text;
  }
  .row {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  input[type="number"] {
    width: 5.5em;
  }
  .check {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .spacer {
    flex: 1;
  }
  .error {
    margin: 0;
    color: var(--danger);
    white-space: pre-wrap;
    font-size: 0.9rem;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
  }
</style>
