<script lang="ts">
  // Workspace: 1–4 panes (layout presets), each with its own account,
  // container and folder; shared transfer panel; layout saved across restarts.
  import { onMount } from "svelte";
  import { getVersion } from "@tauri-apps/api/app";
  import { BUILD_LABEL } from "$lib/build";
  import { api, toError, type Account, type ChangedFile, type UpdateInfo } from "$lib/api";
  import AddAccountDialog from "$lib/accounts/AddAccountDialog.svelte";
  import Pane from "$lib/workspace/Pane.svelte";
  import CommandBar from "$lib/workspace/CommandBar.svelte";
  import TransferPanel from "$lib/transfers/TransferPanel.svelte";
  import SettingsDialog from "$lib/settings/SettingsDialog.svelte";
  import UpdateDialog from "$lib/settings/UpdateDialog.svelte";
  import SaveBackDialog from "$lib/transfers/SaveBackDialog.svelte";
  import PreviewPanel from "$lib/preview/PreviewPanel.svelte";
  import { isLocal, LOCAL_ACCOUNT } from "$lib/shared/local";
  import { drag, getPane } from "$lib/shared/panes.svelte";
  import { forgetAccount } from "$lib/shared/places.svelte";
  import { forgetSyncs } from "$lib/shared/syncs.svelte";
  import { emptyPane, LAYOUTS, loadWorkspace, saveWorkspace, type Layout, type PaneState } from "$lib/workspace/layout";

  const saved0 = loadWorkspace();
  let layout = $state<Layout>(saved0.layout);
  let active = $state(saved0.active);
  let panes = $state<PaneState[]>(saved0.panes);

  $effect(() => {
    saveWorkspace({ layout, active, panes });
  });

  const PREVIEW_KEY = "preview.v1";
  let showPreview = $state(localStorage.getItem(PREVIEW_KEY) === "on");
  function setPreview(on: boolean) {
    showPreview = on;
    localStorage.setItem(PREVIEW_KEY, on ? "on" : "off");
  }

  let accounts = $state<Account[]>([]);
  let accountsLoaded = $state(false);
  const thisComputer = $derived(accounts.find((a) => isLocal(a.id)));
  /** This computer is always there, but alone it is shown only when asked for. */
  const started = $derived(accounts.some((a) => !isLocal(a.id)) || panes.slice(0, layout).some((p) => isLocal(p.accountId)));
  let loadError = $state("");
  let showAdd = $state(false);
  let showSettings = $state(false);
  let appVersion = $state("");
  let paneRefs = $state<(ReturnType<typeof Pane> | null)[]>([]);

  // Opened files that were saved, waiting for "Upload changes?" (one per file).
  let savedFiles = $state<ChangedFile[]>([]);

  onMount(() => {
    const unlisten = api.onOpenedFileChanged((f) => {
      // Saved again while waiting: update it in place.
      savedFiles = savedFiles.some((s) => s.localPath === f.localPath)
        ? savedFiles.map((s) => (s.localPath === f.localPath ? f : s))
        : [...savedFiles, f];
    });
    return () => {
      unlisten.then((u) => u());
    };
  });

  onMount(async () => {
    getVersion().then((v) => (appVersion = v), () => {});
    try {
      accounts = await api.listAccounts();
    } catch (e) {
      loadError = toError(e).message;
    } finally {
      accountsLoaded = true;
    }
  });

  // A newer version of the app: a button in the toolbar, never a pop-up.
  let update = $state<UpdateInfo | null>(null);
  let showUpdate = $state(false);

  onMount(() => {
    const DAY = 24 * 60 * 60 * 1000;
    let last = 0;
    async function check() {
      if (Date.now() - last < DAY || showUpdate) return;
      last = Date.now();
      // Offline, or GitHub is down: the next check will do.
      update = (await api.checkForUpdate(true).catch(() => null)) ?? update;
    }
    check();
    // The app can run for weeks, and timers stop while the computer sleeps.
    const timer = setInterval(check, 60 * 60 * 1000);
    return () => clearInterval(timer);
  });

  function updatePane(i: number, change: Partial<PaneState>) {
    panes[i] = { ...panes[i], ...change };
  }

  function setLayout(n: Layout) {
    layout = n;
    if (active >= n) active = n - 1;
  }

  /** Close pane `i`: the panes after it move up one place. */
  function closePane(i: number) {
    if (layout === 1) return;
    panes = [...panes.slice(0, i), ...panes.slice(i + 1), emptyPane()];
    setLayout((layout - 1) as Layout);
    if (active > i) active--;
  }

  function added(a: Account) {
    showAdd = false;
    accounts = [...accounts.filter((o) => !isLocal(o.id)), a, ...accounts.filter((o) => isLocal(o.id))];
    updatePane(active, { accountId: a.id, container: null, prefix: "" });
  }

  /** Remove an account everywhere; returns an error message on failure. */
  async function removeAccount(id: string): Promise<string | void> {
    try {
      await api.removeAccount(id);
    } catch (e) {
      return toError(e).message;
    }
    accounts = accounts.filter((a) => a.id !== id);
    forgetAccount(id);
    forgetSyncs(id);
    panes = panes.map((p) => (p.accountId === id ? emptyPane() : p));
  }

  function onKeydown(e: KeyboardEvent) {
    // Tab / Shift+Tab moves between panes (not inside dialogs or text fields).
    if (e.key !== "Tab" || layout === 1 || e.ctrlKey || e.metaKey || e.altKey) return;
    if (document.querySelector(".backdrop")) return;
    const t = e.target as HTMLElement;
    if (t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.tagName === "SELECT") return;
    e.preventDefault();
    active = (active + (e.shiftKey ? layout - 1 : 1)) % layout;
  }

  // Label that follows the cursor during an in-app drag.
  const dragLabel = $derived.by(() => {
    if (!drag.src) return "";
    if (drag.reason) return drag.reason;
    const n = drag.src.blobs.length + drag.src.folders.length;
    const what = `${n} item${n === 1 ? "" : "s"}`;
    const loc = drag.target ? getPane(drag.target.paneKey)?.location() : null;
    const where = loc ? `${loc.container}/${drag.target?.prefix ?? ""}` : "";
    return `${drag.mode === "move" ? "Move" : "Copy"} ${what} to ${where}`;
  });
</script>

<svelte:window onkeydown={onKeydown} />

<div class="layout" class:drag-copy={drag.src && drag.target && drag.mode === "copy"}
  class:drag-move={drag.src && drag.target && drag.mode === "move"} class:drag-none={drag.src && !drag.target}>
  <header class="toolbar">
    <span class="title">Azure Blob Client</span>
    {#if appVersion}<span class="version">v{appVersion} · {BUILD_LABEL}</span>{/if}
    <span class="spacer"></span>
    {#if accountsLoaded && started}
      <div class="layouts" role="group" aria-label="Layout">
        {#each LAYOUTS as l (l.n)}
          <button class="layout-btn" class:on={layout === l.n} title={l.title} aria-label={l.title}
            aria-pressed={layout === l.n} onclick={() => setLayout(l.n)}>{l.icon}</button>
        {/each}
      </div>
      <button class="secondary" class:on={showPreview} aria-pressed={showPreview} title="Show the selected file beside the panes"
        onclick={() => setPreview(!showPreview)}>Preview</button>
    {/if}
    {#if update}<button onclick={() => (showUpdate = true)}>Update to {update.version}</button>{/if}
    <button class="secondary" onclick={() => (showAdd = true)}>Add account</button>
    <button class="gear" title="Settings" aria-label="Settings" onclick={() => (showSettings = true)}>⚙︎</button>
  </header>
  {#if accountsLoaded && started}
    <CommandBar commands={paneRefs[active]?.commands() ?? {}} multiPane={layout > 1} />
  {/if}

  <main>
    {#if loadError}<p class="error">{loadError}</p>{/if}
    {#if accountsLoaded && !started}
      <div class="empty">
        <h1>Azure Blob Client</h1>
        <p>Add a storage account to get started.</p>
        <button onclick={() => (showAdd = true)}>Add account</button>
        {#if thisComputer}
          <button class="secondary" onclick={() => updatePane(active, { accountId: LOCAL_ACCOUNT, container: null, prefix: "" })}>Browse {thisComputer.displayName}</button>
        {/if}
      </div>
    {:else if accountsLoaded}
      <div class="work">
        <div class="panes n{layout}">
          {#each panes.slice(0, layout) as p, i (i)}
            <Pane
              bind:this={paneRefs[i]}
              paneKey={`p${i}`}
              order={i}
              {accounts}
              active={i === active}
              showClose={layout > 1}
              accountId={p.accountId}
              container={p.container}
              prefix={p.prefix}
              onchange={(c) => updatePane(i, c)}
              onactivate={() => (active = i)}
              onremoveaccount={removeAccount}
              onclose={() => closePane(i)}
            />
          {/each}
        </div>
        {#if showPreview}
          <PreviewPanel target={paneRefs[active]?.previewTarget() ?? null} onclose={() => setPreview(false)} />
        {/if}
      </div>
    {/if}
  </main>
  <div class="transfers">
    <TransferPanel oncompleted={(t) => paneRefs.forEach((r) => r?.transferCompleted(t))} />
  </div>
</div>

{#if drag.src}
  <div class="drag-label" class:blocked={!drag.target} style:left={`${drag.x + 14}px`} style:top={`${drag.y + 12}px`}>
    {dragLabel}
  </div>
{/if}

{#if showAdd}
  <AddAccountDialog {accounts} onadded={added} oncancel={() => (showAdd = false)} />
{/if}

{#if showSettings}
  <SettingsDialog onclose={() => (showSettings = false)}
    onupdate={(u) => {
      update = u;
      showSettings = false;
      showUpdate = true;
    }} />
{/if}

{#if showUpdate && update}
  <UpdateDialog {update} onclose={() => (showUpdate = false)} />
{/if}

{#if savedFiles.length > 0}
  {#key savedFiles[0].localPath + savedFiles[0].size}
    <SaveBackDialog file={savedFiles[0]} remaining={savedFiles.length - 1} ondone={() => (savedFiles = savedFiles.slice(1))} />
  {/key}
{/if}

<style>
  :global(:root) {
    --bg: #f7f7f8;
    --panel: #ffffff;
    --sidebar: #efeff2;
    --border: #e2e2e6;
    --text: #1b1b1f;
    --muted: #66666f;
    --accent: #0f6cbd;
    --danger: #b3261e;
    font-family: system-ui, -apple-system, "Segoe UI", sans-serif;
    font-size: 14px;
    color: var(--text);
    background: var(--bg);
  }
  @media (prefers-color-scheme: dark) {
    :global(:root) {
      --bg: #1e1e22;
      --panel: #26262b;
      --sidebar: #19191c;
      --border: #3a3a42;
      --text: #ececf1;
      --muted: #9a9aa5;
      --accent: #4ca0e8;
      --danger: #ff8a80;
    }
  }
  :global(body) {
    margin: 0;
  }
  :global(button) {
    font: inherit;
    padding: 6px 14px;
    border-radius: 6px;
    border: 1px solid var(--accent);
    background: var(--accent);
    color: #fff;
    cursor: pointer;
  }
  :global(button:disabled) {
    opacity: 0.5;
    cursor: default;
  }
  :global(button.secondary) {
    background: transparent;
    color: var(--text);
    border-color: var(--border);
  }
  :global(button.danger) {
    background: var(--danger);
    border-color: var(--danger);
  }
  :global(input) {
    font: inherit;
    padding: 6px 8px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg);
    color: inherit;
  }

  .layout {
    display: flex;
    flex-direction: column;
    height: 100vh;
  }
  .layout.drag-copy,
  .layout.drag-move,
  .layout.drag-none {
    user-select: none;
    -webkit-user-select: none;
  }
  .layout.drag-copy,
  .layout.drag-copy :global(*) {
    cursor: copy !important;
  }
  .layout.drag-move,
  .layout.drag-move :global(*) {
    cursor: grabbing !important;
  }
  .layout.drag-none,
  .layout.drag-none :global(*) {
    cursor: not-allowed !important;
  }
  .toolbar {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 12px;
    background: var(--sidebar);
    border-bottom: 1px solid var(--border);
  }
  .title {
    font-weight: 600;
  }
  .version {
    color: var(--muted);
    font-size: 0.8rem;
  }
  .spacer {
    flex: 1;
  }
  .layouts {
    display: flex;
    border: 1px solid var(--border);
    border-radius: 6px;
    overflow: hidden;
  }
  .layout-btn {
    background: transparent;
    color: var(--muted);
    border: none;
    border-radius: 0;
    padding: 3px 10px;
    font-size: 1rem;
  }
  .layout-btn.on {
    background: var(--accent);
    color: #fff;
  }
  .gear {
    background: none;
    border: none;
    color: var(--muted);
    font-size: 1rem;
    padding: 4px 8px;
  }
  .gear:hover {
    color: var(--text);
  }
  main {
    flex: 1;
    min-height: 0;
    padding: 8px;
    display: flex;
    flex-direction: column;
  }
  button.on {
    border-color: var(--accent);
    color: var(--accent);
  }
  .work {
    flex: 1;
    min-height: 0;
    display: flex;
    gap: 8px;
  }
  .panes {
    flex: 1;
    min-width: 0;
    min-height: 0;
    display: grid;
    gap: 8px;
  }
  .panes.n1 {
    grid-template-columns: 1fr;
  }
  .panes.n2 {
    grid-template-columns: 1fr 1fr;
  }
  .panes.n3 {
    grid-template-columns: 1fr 1fr 1fr;
  }
  .panes.n4 {
    grid-template-columns: 1fr 1fr;
    grid-template-rows: 1fr 1fr;
  }
  .transfers {
    min-width: 0;
  }
  .empty {
    margin-top: 15vh;
    text-align: center;
  }
  h1 {
    margin: 0 0 2px;
    font-size: 1.3rem;
  }
  .error {
    color: var(--danger);
    white-space: pre-wrap;
  }
  .drag-label {
    position: fixed;
    z-index: 50;
    pointer-events: none;
    max-width: 360px;
    padding: 4px 10px;
    border-radius: 6px;
    background: var(--accent);
    color: #fff;
    font-size: 0.85rem;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    box-shadow: 0 4px 14px rgb(0 0 0 / 25%);
  }
  .drag-label.blocked {
    background: var(--panel);
    color: var(--muted);
    border: 1px solid var(--border);
  }
</style>
