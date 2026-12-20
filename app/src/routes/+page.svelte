<script lang="ts">
  import { onMount } from "svelte";
  import { getVersion } from "@tauri-apps/api/app";
  import { api, toError, type Account, type CommandError } from "$lib/api";
  import AddAccountDialog from "$lib/AddAccountDialog.svelte";
  import BlobBrowser from "$lib/BlobBrowser.svelte";
  import TransferPanel from "$lib/TransferPanel.svelte";
  import PromptDialog from "$lib/PromptDialog.svelte";
  import SettingsDialog from "$lib/SettingsDialog.svelte";
  import SaveBackDialog from "$lib/SaveBackDialog.svelte";
  import type { ChangedFile } from "$lib/api";

  let accounts = $state<Account[]>([]);
  let selectedId = $state<string | null>(null);
  let showAdd = $state(false);
  let showSettings = $state(false);
  let loadError = $state("");

  let containers = $state<string[] | null>(null);
  let listing = $state(false);
  let listError = $state<CommandError | null>(null);
  let signingIn = $state(false);
  let confirmRemove = $state(false);
  let openContainer = $state<string | null>(null);
  let browser = $state<ReturnType<typeof BlobBrowser> | null>(null);

  let containerPrompt = $state<{ kind: "create" } | { kind: "delete"; name: string } | null>(null);
  let containerNotice = $state("");

  async function createContainer(name: string): Promise<string | void> {
    if (!selectedId) return;
    try {
      await api.createContainer(selectedId, name);
    } catch (e) {
      return toError(e).message;
    }
    containerPrompt = null;
    containerNotice = `Created container ${name}.`;
    await refresh();
  }

  async function deleteContainer(): Promise<string | void> {
    if (!selectedId || containerPrompt?.kind !== "delete") return;
    const name = containerPrompt.name;
    try {
      await api.deleteContainer(selectedId, name);
    } catch (e) {
      return toError(e).message;
    }
    containerPrompt = null;
    containerNotice = `Deleted container ${name}.`;
    await refresh();
  }

  const selected = $derived(accounts.find((a) => a.id === selectedId) ?? null);

  let appVersion = $state("");

  // Opened files that were saved, waiting for "Upload changes?" (one per file).
  let saved = $state<ChangedFile[]>([]);

  onMount(() => {
    const unlisten = api.onOpenedFileChanged((f) => {
      // Saved again while waiting: update it in place.
      saved = saved.some((s) => s.localPath === f.localPath)
        ? saved.map((s) => (s.localPath === f.localPath ? f : s))
        : [...saved, f];
    });
    return () => {
      unlisten.then((u) => u());
    };
  });

  onMount(async () => {
    getVersion().then((v) => (appVersion = v), () => {});
    try {
      accounts = await api.listAccounts();
      if (accounts.length > 0) select(accounts[0].id);
    } catch (e) {
      loadError = toError(e).message;
    }
  });

  async function select(id: string) {
    selectedId = id;
    confirmRemove = false;
    openContainer = null;
    await refresh();
  }

  async function refresh() {
    if (!selectedId) return;
    const id = selectedId;
    listing = true;
    listError = null;
    containers = null;
    try {
      const names = await api.listContainers(id);
      if (selectedId === id) containers = names; // ignore stale responses
    } catch (e) {
      if (selectedId === id) listError = toError(e);
    } finally {
      if (selectedId === id) listing = false;
    }
  }

  async function signIn() {
    if (!selectedId) return;
    signingIn = true;
    try {
      await api.signIn(selectedId);
      await refresh();
    } catch (e) {
      listError = toError(e);
    } finally {
      signingIn = false;
    }
  }

  async function remove() {
    if (!selectedId) return;
    const id = selectedId;
    try {
      await api.removeAccount(id);
      accounts = accounts.filter((a) => a.id !== id);
      selectedId = null;
      containers = null;
      listError = null;
      confirmRemove = false;
      if (accounts.length > 0) select(accounts[0].id);
    } catch (e) {
      listError = toError(e);
    }
  }

  function added(a: Account) {
    showAdd = false;
    accounts = [...accounts, a];
    select(a.id);
  }
</script>

<div class="layout">
  <aside>
    <header>
      <span class="title">Accounts</span>
      <button class="icon" title="Add account" aria-label="Add account" onclick={() => (showAdd = true)}>+</button>
    </header>
    {#if loadError}<p class="error small">{loadError}</p>{/if}
    <nav>
      {#each accounts as a (a.id)}
        <button class="account" class:selected={a.id === selectedId} onclick={() => select(a.id)}>
          <span class="name">{a.displayName}</span>
          <span class="meta">{a.accountName} · {a.authType === "entra" ? "Entra ID" : "Key"}</span>
        </button>
      {/each}
    </nav>
    <footer class="version">
      <span>{appVersion ? `Azure Blob Client v${appVersion}` : ""}</span>
      <button class="gear" title="Settings" aria-label="Settings" onclick={() => (showSettings = true)}>⚙︎</button>
    </footer>
  </aside>

  <main>
    {#if !selected}
      <div class="empty">
        <h1>Azure Blob Client</h1>
        <p>Add a storage account to get started.</p>
        <button onclick={() => (showAdd = true)}>Add account</button>
      </div>
    {:else}
      <header class="toolbar">
        <div>
          <h1>{selected.displayName}</h1>
          <span class="meta">{selected.accountName}.blob.core.windows.net ·
            {selected.authType === "entra" ? "Microsoft Entra ID" : "Account key / connection string"}</span>
        </div>
        <div class="tools">
          <button class="secondary" onclick={() => (openContainer && browser ? browser.refresh() : refresh())}
            disabled={listing}>Refresh</button>
          {#if confirmRemove}
            <span class="confirm">Remove this account?</span>
            <button class="danger" onclick={remove}>Remove</button>
            <button class="secondary" onclick={() => (confirmRemove = false)}>Cancel</button>
          {:else}
            <button class="secondary" onclick={() => (confirmRemove = true)}>Remove…</button>
          {/if}
        </div>
      </header>

      <section>
        {#if listing}
          <p class="muted">Loading containers…</p>
        {:else if listError?.code === "sign_in_required"}
          <div class="notice">
            <p>Sign-in required. {listError.message}</p>
            <button onclick={signIn} disabled={signingIn}>{signingIn ? "Waiting for sign-in…" : "Sign in"}</button>
          </div>
        {:else if listError}
          <p class="error">{listError.message}</p>
        {:else if openContainer}
          <BlobBrowser
            bind:this={browser}
            accountId={selected.id}
            container={openContainer}
            onback={() => (openContainer = null)}
            onerror={(e) => {
              openContainer = null;
              listError = e;
            }}
          />
        {:else if containers}
          <div class="list-head">
            <h2>{containers.length} container{containers.length === 1 ? "" : "s"}</h2>
            <button class="secondary" onclick={() => (containerPrompt = { kind: "create" })}>New container</button>
          </div>
          {#if containerNotice}<p class="muted">{containerNotice}</p>{/if}
          <ul class="list">
            {#each containers as c}
              <li class="container-row">
                <button class="row-link" onclick={() => (openContainer = c)}>🗄️ {c}</button>
                <button class="icon-btn" title={`Delete container ${c}`} aria-label={`Delete container ${c}`}
                  onclick={() => (containerPrompt = { kind: "delete", name: c })}>🗑</button>
              </li>
            {/each}
          </ul>
        {/if}
      </section>
    {/if}
  </main>
  <div class="transfers">
    <TransferPanel oncompleted={(t) => browser?.transferCompleted(t)} />
  </div>
</div>

{#if showAdd}
  <AddAccountDialog onadded={added} oncancel={() => (showAdd = false)} />
{/if}

{#if showSettings}
  <SettingsDialog onclose={() => (showSettings = false)} />
{/if}

{#if saved.length > 0}
  {#key saved[0].localPath + saved[0].size}
    <SaveBackDialog file={saved[0]} remaining={saved.length - 1} ondone={() => (saved = saved.slice(1))} />
  {/key}
{/if}

{#if containerPrompt?.kind === "create"}
  <PromptDialog
    title="New container"
    label="Container name"
    placeholder="e.g. backups-2026"
    confirmText="Create"
    hint="3–63 characters: lowercase letters, digits and single hyphens; must start and end with a letter or digit."
    onsubmit={createContainer}
    oncancel={() => (containerPrompt = null)}
  />
{:else if containerPrompt?.kind === "delete"}
  <PromptDialog
    title={`Delete container ${containerPrompt.name}?`}
    label={`Type ${containerPrompt.name} to confirm`}
    confirmText="Delete container"
    danger
    mustEqual={containerPrompt.name}
    hint="Deletes the container and every blob in it. Containers are not covered by blob soft delete unless container soft delete is enabled on the account."
    onsubmit={deleteContainer}
    oncancel={() => (containerPrompt = null)}
  />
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
    display: grid;
    grid-template-columns: 240px 1fr;
    grid-template-rows: 1fr auto;
    height: 100vh;
  }
  .transfers {
    grid-column: 2;
    min-width: 0;
  }
  aside {
    grid-row: 1 / span 2;
    background: var(--sidebar);
    border-right: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }
  aside header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 12px 12px 8px 16px;
  }
  .title {
    font-weight: 600;
    color: var(--muted);
    text-transform: uppercase;
    font-size: 0.75rem;
    letter-spacing: 0.05em;
  }
  .icon {
    padding: 0 9px;
    font-size: 1.1rem;
    line-height: 1.6;
  }
  .version {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-top: auto;
    padding: 4px 4px 4px 16px;
    font-size: 0.75rem;
    color: var(--muted);
    border-top: 1px solid var(--border);
  }
  .gear {
    background: none;
    border: none;
    color: var(--muted);
    font-size: 1rem;
    padding: 4px 10px;
  }
  .gear:hover {
    color: var(--text);
  }
  nav {
    overflow-y: auto;
    padding: 0 8px 8px;
  }
  .account {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    width: 100%;
    text-align: left;
    background: transparent;
    border: 1px solid transparent;
    color: var(--text);
    padding: 8px 10px;
    margin-bottom: 2px;
  }
  .account:hover {
    background: var(--panel);
  }
  .account.selected {
    background: var(--panel);
    border-color: var(--border);
  }
  .name {
    font-weight: 500;
  }
  .meta,
  .muted {
    color: var(--muted);
    font-size: 0.85rem;
  }
  main {
    overflow-y: auto;
    min-height: 0;
    padding: 20px 24px;
  }
  .empty {
    margin-top: 15vh;
    text-align: center;
  }
  .toolbar {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    gap: 16px;
    border-bottom: 1px solid var(--border);
    padding-bottom: 12px;
  }
  h1 {
    margin: 0 0 2px;
    font-size: 1.3rem;
  }
  h2 {
    font-size: 0.95rem;
    margin: 16px 0 8px;
  }
  .tools {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .confirm {
    color: var(--danger);
  }
  .list {
    list-style: none;
    padding: 0;
    margin: 0;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--panel);
  }
  .list li {
    padding: 8px 12px;
    border-bottom: 1px solid var(--border);
  }
  .list li:last-child {
    border-bottom: none;
  }
  .list li {
    padding: 0;
  }
  .row-link {
    width: 100%;
    text-align: left;
    background: none;
    border: none;
    color: var(--text);
    padding: 8px 12px;
    border-radius: 0;
  }
  .list-head {
    display: flex;
    justify-content: space-between;
    align-items: center;
  }
  .container-row {
    display: flex;
    align-items: center;
  }
  .icon-btn {
    background: none;
    border: none;
    color: var(--muted);
    padding: 4px 12px;
  }
  .icon-btn:hover {
    color: var(--danger);
  }
  .row-link:hover {
    background: var(--bg);
  }
  .notice {
    margin-top: 16px;
    padding: 12px 16px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--panel);
  }
  .error {
    color: var(--danger);
    white-space: pre-wrap;
  }
  .small {
    padding: 0 16px;
    font-size: 0.85rem;
  }
</style>
