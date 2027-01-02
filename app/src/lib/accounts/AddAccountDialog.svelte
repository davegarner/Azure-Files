<script lang="ts">
  import { api, toError, type Account, type Site } from "$lib/api";
  import { copyField } from "$lib/shared/copyText";

  let { accounts, onadded, oncancel }: { accounts: Account[]; onadded: (a: Account) => void; oncancel: () => void } = $props();

  // Entra app registration IDs are remembered between additions (not secret).
  const LAST_TENANT = "lastTenantId";
  const LAST_CLIENT = "lastClientId";

  type Kind = "azure" | "s3" | "onedrive" | "sharepoint";
  let kind = $state<Kind>("azure");
  /** How to reach an Azure storage account. */
  let azureAuth = $state<"entra" | "connection_string">("entra");

  let displayName = $state("");
  let connectionString = $state("");
  let accountName = $state("");
  let tenantId = $state(localStorage.getItem(LAST_TENANT) ?? "");
  let clientId = $state(localStorage.getItem(LAST_CLIENT) ?? "");
  let accessKeyId = $state("");
  let secretAccessKey = $state("");
  let region = $state("");
  let endpoint = $state("");
  let bucket = $state("");

  // OneDrive and SharePoint sign in with the app's own registration unless these are filled in.
  let ownTenantId = $state("");
  let ownClientId = $state("");
  /** SharePoint account whose sign-in to go on with; "" = sign in. */
  let reuse = $state("");
  /** Sites to choose from; null until signed in to SharePoint. */
  let sites = $state<Site[] | null>(null);
  let siteId = $state("");
  let siteQuery = $state("");
  let searched = $state(false);
  let searching = $state(false);
  let approvalLink = $state("");
  let approvalField = $state<HTMLInputElement>();
  let copied = $state(false);

  let busy = $state(false);
  let error = $state("");

  const usesEntra = $derived(kind === "azure" && azureAuth === "entra");
  const microsoft365 = $derived(kind === "onedrive" || kind === "sharepoint");
  const sharePointAccounts = $derived(accounts.filter((a) => a.provider === "sharepoint"));
  const site = $derived(sites?.find((s) => s.id === siteId));
  /** The submit button opens the browser. */
  const opensBrowser = $derived(usesEntra || kind === "onedrive" || (kind === "sharepoint" && !sites && !reuse));
  const filled = (...values: string[]) => values.every((v) => v.trim() !== "");
  const canSubmit = $derived(
    !busy &&
      (microsoft365 || filled(displayName)) &&
      (kind === "s3"
        ? filled(accessKeyId, secretAccessKey)
        : kind === "onedrive"
          ? true
          : kind === "sharepoint"
            ? !sites || !!site
            : azureAuth === "connection_string"
              ? filled(connectionString)
              : filled(accountName, tenantId, clientId)),
  );

  async function add(): Promise<Account> {
    if (kind === "s3") {
      return api.addS3Account(displayName, accessKeyId, secretAccessKey, region, endpoint.trim() || null, bucket.trim() || null);
    }
    if (kind === "onedrive") return api.addOneDriveAccount(displayName, ownTenantId, ownClientId);
    if (azureAuth === "connection_string") return api.addConnectionStringAccount(displayName, connectionString);
    return api.addEntraAccount(displayName, accountName, tenantId, clientId);
  }

  function show(found: Site[]) {
    sites = found;
    siteId = found.length === 1 ? found[0].id : "";
  }

  async function findSites() {
    if (!filled(siteQuery) || searching) return;
    searching = true;
    error = "";
    try {
      show(await api.findSharePointSites(siteQuery));
      searched = true;
    } catch (e) {
      error = toError(e).message;
    } finally {
      searching = false;
    }
  }

  /** Another storage type starts over. */
  function kindChanged() {
    void api.cancelSignIn();
    sites = null;
    siteQuery = "";
    searched = false;
    error = "";
    approvalLink = "";
    copied = false;
    if (microsoft365) api.adminApprovalLink(kind === "sharepoint").then((l) => (approvalLink = l), () => {});
  }

  /** While the browser is open, Cancel only stops waiting for it. */
  let stopped = false;
  function cancel() {
    void api.cancelSignIn();
    if (busy) stopped = true;
    else oncancel();
  }

  async function submit(event: Event) {
    event.preventDefault();
    if (!canSubmit) return;
    busy = true;
    stopped = false;
    error = "";
    try {
      if (kind === "sharepoint" && !sites) {
        show(await api.openSharePoint(ownTenantId, ownClientId, reuse || null));
        searched = false;
        return;
      }
      const account = kind === "sharepoint" ? await api.addSharePointAccount(displayName, $state.snapshot(site!)) : await add();
      if (usesEntra) {
        localStorage.setItem(LAST_TENANT, tenantId.trim());
        localStorage.setItem(LAST_CLIENT, clientId.trim());
      }
      onadded(account);
    } catch (e) {
      if (!stopped) error = toError(e).message;
    } finally {
      busy = false;
    }
  }
</script>

{#snippet entraIds()}
  <label>Tenant ID
    <input bind:value={tenantId} placeholder="00000000-0000-0000-0000-000000000000" disabled={busy} />
  </label>
  <label>Client (application) ID
    <input bind:value={clientId} placeholder="00000000-0000-0000-0000-000000000000" disabled={busy} />
  </label>
{/snippet}

{#snippet signInOptions()}
  <details>
    <summary>Sign-in options for organizations</summary>
    <div class="options">
      {#if approvalLink}
        <label>If sign-in says approval is needed, send this link to your administrator
          <span class="row">
            <input bind:this={approvalField} value={approvalLink} readonly />
            <button type="button" class="secondary"
              onclick={async () => (copied = !!approvalField && (await copyField(approvalField)))}>{copied ? "Copied" : "Copy"}</button>
          </span>
        </label>
        <p class="hint">
          After they approve, their browser may show a page that can't be reached. That is expected.
        </p>
      {/if}
      <label>Tenant ID <span class="optional">(optional)</span>
        <input bind:value={ownTenantId} placeholder="Only to sign in to a particular organization" disabled={busy} />
      </label>
      <label>Client (application) ID <span class="optional">(optional)</span>
        <input bind:value={ownClientId} placeholder="Only for your own app registration" disabled={busy} />
      </label>
      <p class="hint">
        Your own registration needs the Microsoft Graph delegated permission
        {kind === "sharepoint" ? "Files.ReadWrite.All and Sites.Read.All" : "Files.ReadWrite.All"}.
      </p>
    </div>
  </details>
{/snippet}

<div class="backdrop" role="presentation">
  <form class="dialog" onsubmit={submit} aria-labelledby="add-title">
    <h2 id="add-title">Add storage account</h2>

    <label>Storage type
      <select bind:value={kind} onchange={kindChanged} disabled={busy}>
        <option value="azure">Azure Blob Storage</option>
        <option value="s3">Amazon S3</option>
        <option value="onedrive">OneDrive</option>
        <option value="sharepoint">SharePoint Online</option>
      </select>
    </label>

    {#if kind === "azure"}
      <div class="tabs" role="tablist">
        <button type="button" role="tab" aria-selected={azureAuth === "entra"} class:active={azureAuth === "entra"}
          onclick={() => (azureAuth = "entra")} disabled={busy}>Microsoft Entra ID</button>
        <button type="button" role="tab" aria-selected={azureAuth === "connection_string"}
          class:active={azureAuth === "connection_string"} onclick={() => (azureAuth = "connection_string")}
          disabled={busy}>Account key / connection string</button>
      </div>
    {/if}

    {#if kind !== "sharepoint" || sites}
      <label>Display name {#if microsoft365}<span class="optional">(optional)</span>{/if}
        <input bind:value={displayName} disabled={busy}
          placeholder={kind === "onedrive" ? "OneDrive" : kind === "sharepoint" ? (site?.displayName ?? "Name of the site") : "e.g. Production"} />
      </label>
    {/if}

    {#if kind === "s3"}
      <label>Access key ID
        <input bind:value={accessKeyId} autocomplete="off" placeholder="AKIA…" disabled={busy} />
      </label>
      <label>Secret access key
        <input type="password" autocomplete="off" bind:value={secretAccessKey} disabled={busy} />
      </label>
      <label>Region
        <input bind:value={region} placeholder="us-east-1" disabled={busy} />
      </label>
      <label>Endpoint <span class="optional">(optional)</span>
        <input bind:value={endpoint} placeholder="Leave empty for Amazon S3" disabled={busy} />
      </label>
      <label>Bucket <span class="optional">(optional)</span>
        <input bind:value={bucket} placeholder="Leave empty to list all buckets" disabled={busy} />
      </label>
      <p class="hint">
        Set an endpoint for S3-compatible storage such as MinIO or Cloudflare R2. Name a bucket if the key
        isn't allowed to list buckets. The key is stored in your system keychain, never in a file.
      </p>
    {:else if kind === "onedrive"}
      <p class="hint">Your browser opens to sign in with your work, school or personal Microsoft account.</p>
      {@render signInOptions()}
    {:else if kind === "sharepoint"}
      {#if !sites}
        {#if sharePointAccounts.length}
          <label>Sign-in
            <select bind:value={reuse} disabled={busy}>
              <option value="">Sign in with Microsoft</option>
              {#each sharePointAccounts as a (a.id)}<option value={a.id}>Same as {a.displayName}</option>{/each}
            </select>
          </label>
        {/if}
        <p class="hint">
          {reuse ? "Next, choose" : "Your browser opens to sign in with your work or school account. Then choose"} a site.
          Each site is added as its own account.
        </p>
        {#if !reuse}{@render signInOptions()}{/if}
      {:else}
        <label>Find a site
          <span class="row">
            <input bind:value={siteQuery} placeholder="Name or web address" disabled={busy}
              onkeydown={(e) => {
                if (e.key !== "Enter") return;
                e.preventDefault();
                void findSites();
              }} />
            <button type="button" class="secondary" onclick={findSites} disabled={busy || searching || !filled(siteQuery)}>
              {searching ? "Searching…" : "Search"}
            </button>
          </span>
        </label>
        {#if sites.length}
          <div class="sites" role="radiogroup" aria-label={searched ? "Sites found" : "Sites you follow"}>
            {#each sites as s (s.id)}
              <label>
                <input type="radio" name="site" value={s.id} bind:group={siteId} disabled={busy} />
                <span>{s.displayName || s.webUrl || s.id}{#if s.webUrl}<small>{s.webUrl}</small>{/if}</span>
              </label>
            {/each}
          </div>
        {:else}
          <p class="hint">{searched ? "No sites found." : "You don't follow any sites yet. Search for one above."}</p>
        {/if}
      {/if}
    {:else if azureAuth === "entra"}
      <label>Storage account name
        <input bind:value={accountName} placeholder="mystorageaccount" disabled={busy} />
      </label>
      {@render entraIds()}
      <p class="hint">Your browser opens to sign in. You need a Storage Blob Data role on the account.</p>
    {:else}
      <label>Connection string
        <input type="password" autocomplete="off" bind:value={connectionString}
          placeholder="DefaultEndpointsProtocol=https;AccountName=…;AccountKey=…" disabled={busy} />
      </label>
      <p class="hint">Stored in your system keychain, never in a file.</p>
    {/if}

    {#if error}<p class="error" role="alert">{error}</p>{/if}

    <div class="actions">
      <button type="button" class="secondary" onclick={cancel} disabled={busy && !opensBrowser}>{busy && opensBrowser ? "Stop waiting" : "Cancel"}</button>
      <button type="submit" disabled={!canSubmit}>
        {#if busy}{opensBrowser ? "Waiting for sign-in…" : "Connecting…"}
        {:else if kind === "sharepoint" && !sites}{reuse ? "Continue" : "Sign in with Microsoft"}
        {:else if kind === "onedrive"}Sign in with Microsoft
        {:else}Add account{/if}
      </button>
    </div>
  </form>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgb(0 0 0 / 35%);
    display: grid;
    place-items: center;
    z-index: 10;
  }
  .dialog {
    width: min(520px, calc(100vw - 32px));
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 20px;
    display: flex;
    flex-direction: column;
    gap: 12px;
    box-shadow: 0 12px 40px rgb(0 0 0 / 25%);
  }
  h2 {
    margin: 0;
    font-size: 1.1rem;
  }
  .tabs {
    display: flex;
    gap: 4px;
    border-bottom: 1px solid var(--border);
  }
  .tabs button {
    background: none;
    border: none;
    border-bottom: 2px solid transparent;
    color: var(--muted);
    padding: 6px 10px;
    border-radius: 0;
  }
  .tabs button.active {
    color: var(--text);
    border-bottom-color: var(--accent);
  }
  label {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 0.9rem;
  }
  select {
    font: inherit;
    padding: 6px 8px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg);
    color: inherit;
  }
  .optional {
    color: var(--muted);
    font-weight: normal;
  }
  label:has(.optional) {
    display: grid;
    grid-template-columns: auto 1fr;
    column-gap: 6px;
  }
  label:has(.optional) input {
    grid-column: 1 / -1;
  }
  .hint {
    margin: 0;
    color: var(--muted);
    font-size: 0.85rem;
  }
  details {
    font-size: 0.9rem;
  }
  summary {
    cursor: pointer;
    color: var(--muted);
  }
  .options {
    display: flex;
    flex-direction: column;
    gap: 10px;
    margin-top: 10px;
  }
  .row {
    display: flex;
    gap: 6px;
  }
  .row input {
    flex: 1;
    min-width: 0;
  }
  .sites {
    margin: 0;
    padding: 4px;
    border: 1px solid var(--border);
    border-radius: 6px;
    max-height: 220px;
    overflow-y: auto;
  }
  .sites label {
    flex-direction: row;
    align-items: center;
    gap: 8px;
    padding: 4px 6px;
  }
  .sites span {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .sites small {
    display: block;
    color: var(--muted);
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
    gap: 8px;
    margin-top: 4px;
  }
</style>
