<script lang="ts">
  // One pane of the workspace: pick an account, list its containers, and
  // browse one. Where it points is owned by the page (saved across restarts).
  import { onDestroy, untrack } from "svelte";
  import { api, toError, type Account, type CommandError, type TransferInfo } from "$lib/api";
  import BlobBrowser from "$lib/browser/BlobBrowser.svelte";
  import UsageDialog from "$lib/browser/UsageDialog.svelte";
  import { isLocal } from "$lib/shared/local";
  import PromptDialog from "$lib/shared/PromptDialog.svelte";
  import type { Commands } from "$lib/shared/commands";
  import { ContextMenu, menuText, SEPARATOR, type MenuEntry } from "$lib/shared/nativeMenu";
  import { places, type Place } from "$lib/shared/places.svelte";

  let {
    paneKey,
    order,
    accounts,
    active,
    showClose,
    accountId,
    container,
    prefix,
    onchange,
    onactivate,
    onremoveaccount,
    onclose,
  }: {
    paneKey: string;
    order: number;
    accounts: Account[];
    active: boolean;
    showClose: boolean;
    accountId: string | null;
    container: string | null;
    prefix: string;
    onchange: (s: { accountId?: string | null; container?: string | null; prefix?: string }) => void;
    onactivate: () => void;
    onremoveaccount: (id: string) => Promise<string | void>;
    onclose: () => void;
  } = $props();

  let containers = $state<string[] | null>(null);
  let listing = $state(false);
  let listError = $state<CommandError | null>(null);
  let signingIn = $state(false);
  let confirmRemove = $state(false);
  let browser = $state<ReturnType<typeof BlobBrowser> | null>(null);
  let containerPrompt = $state<{ kind: "create" } | { kind: "delete"; name: string } | null>(null);
  let containerNotice = $state("");
  /** The container whose use of space is shown. */
  let usageOf = $state<string | null>(null);

  const account = $derived(accounts.find((a) => a.id === accountId) ?? null);
  /** What this account calls its top-level roots. */
  const rootWord = $derived(
    { azure_blob: "container", s3: "bucket", onedrive: "drive", sharepoint: "library", local: "location" }[account?.provider ?? "azure_blob"],
  );
  const rootWords = $derived(rootWord === "library" ? "libraries" : `${rootWord}s`);
  /** Drives and libraries are managed in OneDrive / SharePoint, and folders of this computer by its system. */
  const canManageRoots = $derived(account?.provider !== "onedrive" && account?.provider !== "sharepoint" && !isLocal(accountId));
  const RootWord = $derived(rootWord[0].toUpperCase() + rootWord.slice(1));

  // The account vanished (removed) or none chosen yet: use the first one.
  $effect(() => {
    if (!account && accounts.length > 0) onchange({ accountId: accounts[0].id, container: null, prefix: "" });
  });

  // Props come from the page's pane object, so reading `accountId` directly
  // would also re-run on folder changes; a derived only changes with the value.
  const accountKey = $derived(accountId);

  // List containers whenever the account changes.
  $effect(() => {
    accountKey;
    untrack(() => {
      confirmRemove = false;
      containerNotice = "";
      refreshContainers();
    });
  });

  async function refreshContainers() {
    const id = accountId;
    if (!id) return;
    listing = true;
    listError = null;
    containers = null;
    try {
      const names = await api.listContainers(id);
      if (accountId === id) containers = names; // ignore stale responses
    } catch (e) {
      if (accountId === id) listError = toError(e);
    } finally {
      if (accountId === id) listing = false;
    }
  }

  export function refresh() {
    if (container && browser) browser.refresh();
    else refreshContainers();
  }

  /** For the top button bar: the browser's commands, or just Refresh on the container list. */
  export function commands(): Commands {
    if (container && browser) return browser.commands();
    return { refresh: { enabled: !!account && !listing, run: refreshContainers } };
  }

  export function transferCompleted(t: TransferInfo) {
    browser?.transferCompleted(t);
  }

  /** The file selected here, for the preview pane. */
  export function previewTarget() {
    const blob = container && browser ? browser.previewTarget() : null;
    return blob && accountId && container ? { accountId, container, blob } : null;
  }

  const menu = new ContextMenu();
  onDestroy(() => menu.dispose());

  function goTo(p: Place) {
    if (p.accountId === accountId && p.container === container && browser) browser.openFolder(p.prefix);
    else onchange({ accountId: p.accountId, container: p.container, prefix: p.prefix });
  }

  function showPlaces() {
    const entry = (p: Place): MenuEntry => {
      const name = accounts.find((a) => a.id === p.accountId)?.displayName ?? "";
      return { text: menuText(`${p.container}/${p.prefix}  —  ${name}`), action: () => goTo(p) };
    };
    const section = (title: string, list: Place[], empty: string): MenuEntry[] => {
      const known = list.filter((p) => accounts.some((a) => a.id === p.accountId));
      return [{ text: title, enabled: false }, ...(known.length ? known.map(entry) : [{ text: empty, enabled: false }])];
    };
    void menu.show([
      ...section("Favourites", places.favourites, "None yet: click ☆ next to a folder's path"),
      SEPARATOR,
      ...section("Recent", places.recent, "None yet"),
    ]);
  }

  async function signIn() {
    if (!accountId) return;
    signingIn = true;
    try {
      await api.signIn(accountId);
      await refreshContainers();
    } catch (e) {
      listError = toError(e);
    } finally {
      signingIn = false;
    }
  }

  async function removeAccount() {
    if (!accountId) return;
    const msg = await onremoveaccount(accountId);
    if (msg) listError = { code: "internal", message: msg };
    confirmRemove = false;
  }

  async function createContainer(name: string): Promise<string | void> {
    if (!accountId) return;
    try {
      await api.createContainer(accountId, name);
    } catch (e) {
      return toError(e).message;
    }
    containerPrompt = null;
    containerNotice = `Created ${rootWord} ${name}.`;
    await refreshContainers();
  }

  async function deleteContainer(): Promise<string | void> {
    if (!accountId || containerPrompt?.kind !== "delete") return;
    const name = containerPrompt.name;
    try {
      await api.deleteContainer(accountId, name);
    } catch (e) {
      return toError(e).message;
    }
    containerPrompt = null;
    containerNotice = `Deleted ${rootWord} ${name}.`;
    await refreshContainers();
  }
</script>

<section class="pane" class:active data-pane={paneKey} onpointerdowncapture={onactivate} onfocusin={onactivate}
  aria-label={`Pane ${order + 1}`}>
  <header>
    <select value={accountId ?? ""} aria-label="Storage account" title={account?.provider === "azure_blob" ? `${account.accountName}.blob.core.windows.net` : ""}
      onchange={(e) => onchange({ accountId: e.currentTarget.value, container: null, prefix: "" })}>
      {#each accounts as a (a.id)}
        <option value={a.id}>{a.displayName}{isLocal(a.id) ? "" : ` (${a.accountName} · ${a.authType === "entra" ? "Entra ID" : "Key"})`}</option>
      {/each}
    </select>
    <button class="secondary small" onclick={showPlaces} title="Favourite and recent folders">★ Places</button>
    <span class="spacer"></span>
    <button class="secondary small" onclick={refresh} disabled={listing}>Refresh</button>
    {#if confirmRemove}
      <span class="confirm">Remove account?</span>
      <button class="danger small" onclick={removeAccount}>Remove</button>
      <button class="secondary small" onclick={() => (confirmRemove = false)}>Cancel</button>
    {:else if !isLocal(accountId)}
      <button class="secondary small" onclick={() => (confirmRemove = true)} disabled={!account}
        title="Remove this account from the app (all panes)">Remove…</button>
    {/if}
    {#if showClose}
      <button class="close" title="Close pane" aria-label="Close pane" onclick={onclose}>×</button>
    {/if}
  </header>

  <div class="body">
    {#if !account}
      <p class="muted">No account.</p>
    {:else if listing}
      <p class="muted">Loading {rootWords}…</p>
    {:else if listError?.code === "sign_in_required"}
      <div class="notice">
        <p>Sign-in required. {listError.message}</p>
        <button onclick={signIn} disabled={signingIn}>{signingIn ? "Waiting for sign-in…" : "Sign in"}</button>
      </div>
    {:else if listError}
      <p class="error">{listError.message}</p>
    {:else if container}
      {#key account.id + "/" + container}
        <BlobBrowser
          bind:this={browser}
          accountId={account.id}
          {container}
          {paneKey}
          {order}
          {active}
          initialPrefix={untrack(() => prefix)}
          onnavigate={(p) => onchange({ prefix: p })}
          onback={() => onchange({ container: null, prefix: "" })}
          onerror={(e) => {
            onchange({ container: null, prefix: "" });
            listError = e;
          }}
        />
      {/key}
    {:else if containers}
      <div class="list-head">
        <h2>{containers.length} {containers.length === 1 ? rootWord : rootWords}</h2>
        {#if canManageRoots}
          <button class="secondary small" onclick={() => (containerPrompt = { kind: "create" })}>New {rootWord}</button>
        {/if}
      </div>
      {#if containerNotice}<p class="muted">{containerNotice}</p>{/if}
      <ul class="list">
        {#each containers as c}
          <li class="container-row">
            <button class="row-link" onclick={() => onchange({ container: c, prefix: "" })}>{isLocal(accountId) ? "💻" : "🗄️"} {c}</button>
            <button class="icon-btn" title={`What takes up the space in ${c}`} aria-label={`Storage breakdown of ${c}`}
              onclick={() => (usageOf = c)}>📊</button>
            {#if canManageRoots}
              <button class="icon-btn danger" title={`Delete ${rootWord} ${c}`} aria-label={`Delete ${rootWord} ${c}`}
                onclick={() => (containerPrompt = { kind: "delete", name: c })}>🗑</button>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
  </div>
</section>

{#if containerPrompt?.kind === "create"}
  <PromptDialog
    title={`New ${rootWord}`}
    label={`${RootWord} name`}
    placeholder="e.g. backups-2026"
    confirmText="Create"
    hint="3–63 characters: lowercase letters, digits and single hyphens; must start and end with a letter or digit."
    onsubmit={createContainer}
    oncancel={() => (containerPrompt = null)}
  />
{:else if containerPrompt?.kind === "delete"}
  <PromptDialog
    title={`Delete ${rootWord} ${containerPrompt.name}?`}
    label={`Type ${containerPrompt.name} to confirm`}
    confirmText={`Delete ${rootWord}`}
    danger
    mustEqual={containerPrompt.name}
    hint={account?.provider === "s3"
      ? "S3 only deletes a bucket that is already empty. Delete its contents first."
      : "Deletes the container and every blob in it. Containers are not covered by blob soft delete unless container soft delete is enabled on the account."}
    onsubmit={deleteContainer}
    oncancel={() => (containerPrompt = null)}
  />
{/if}

{#if usageOf !== null && accountId}
  <UsageDialog {accountId} container={usageOf} prefix=""
    explain={(e) => {
      const err = toError(e);
      if (err.code !== "sign_in_required") return err.message;
      usageOf = null;
      listError = err;
    }}
    onopen={(prefix) => {
      const opened = usageOf;
      usageOf = null;
      onchange({ container: opened, prefix });
    }}
    onclose={() => (usageOf = null)} />
{/if}

<style>
  .pane {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--bg);
    overflow: hidden;
    /* BlobBrowser hides columns by this container's width. */
    container: pane / inline-size;
  }
  .pane.active {
    border-color: var(--accent);
    box-shadow: 0 0 0 1px var(--accent);
  }
  header {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 6px 8px;
    border-bottom: 1px solid var(--border);
    background: var(--panel);
  }
  select {
    font: inherit;
    min-width: 0;
    max-width: 60%;
    padding: 4px 6px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg);
    color: inherit;
  }
  .spacer {
    flex: 1;
  }
  :global(button.small) {
    padding: 3px 10px;
    font-size: 0.85rem;
  }
  .close {
    background: none;
    border: none;
    color: var(--muted);
    font-size: 1.1rem;
    padding: 0 6px;
  }
  .close:hover {
    color: var(--text);
  }
  .confirm {
    color: var(--danger);
    font-size: 0.85rem;
  }
  .body {
    flex: 1;
    overflow: auto;
    padding: 4px 12px 12px;
    min-height: 0;
  }
  h2 {
    font-size: 0.95rem;
    margin: 12px 0 8px;
  }
  .muted {
    color: var(--muted);
    font-size: 0.85rem;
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
    padding: 0;
    border-bottom: 1px solid var(--border);
  }
  .list li:last-child {
    border-bottom: none;
  }
  .row-link {
    flex: 1;
    text-align: left;
    background: none;
    border: none;
    color: var(--text);
    padding: 8px 12px;
    border-radius: 0;
  }
  .row-link:hover {
    background: var(--bg);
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
    color: var(--text);
  }
  .icon-btn.danger {
    background: none;
    border: none;
  }
  .icon-btn.danger:hover {
    color: var(--danger);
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
</style>
