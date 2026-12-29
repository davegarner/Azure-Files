<script lang="ts">
  import { api, toError, type Account } from "$lib/api";

  let { onadded, oncancel }: { onadded: (a: Account) => void; oncancel: () => void } = $props();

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
  let siteUrl = $state("");

  let busy = $state(false);
  let error = $state("");

  /** Signs in through the browser with an Entra app registration. */
  const usesEntra = $derived(kind === "onedrive" || kind === "sharepoint" || (kind === "azure" && azureAuth === "entra"));
  const filled = (...values: string[]) => values.every((v) => v.trim() !== "");
  const canSubmit = $derived(
    !busy &&
      filled(displayName) &&
      (kind === "s3"
        ? filled(accessKeyId, secretAccessKey)
        : kind === "onedrive"
          ? filled(tenantId, clientId)
          : kind === "sharepoint"
            ? filled(tenantId, clientId, siteUrl)
            : azureAuth === "connection_string"
              ? filled(connectionString)
              : filled(accountName, tenantId, clientId)),
  );

  async function add(): Promise<Account> {
    if (kind === "s3") {
      return api.addS3Account(displayName, accessKeyId, secretAccessKey, region, endpoint.trim() || null, bucket.trim() || null);
    }
    if (kind === "onedrive") return api.addGraphAccount(displayName, tenantId, clientId, null);
    if (kind === "sharepoint") return api.addGraphAccount(displayName, tenantId, clientId, siteUrl);
    if (azureAuth === "connection_string") return api.addConnectionStringAccount(displayName, connectionString);
    return api.addEntraAccount(displayName, accountName, tenantId, clientId);
  }

  async function submit(event: Event) {
    event.preventDefault();
    busy = true;
    error = "";
    try {
      const account = await add();
      if (usesEntra) {
        localStorage.setItem(LAST_TENANT, tenantId.trim());
        localStorage.setItem(LAST_CLIENT, clientId.trim());
      }
      onadded(account);
    } catch (e) {
      error = toError(e).message;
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

<div class="backdrop" role="presentation">
  <form class="dialog" onsubmit={submit} aria-labelledby="add-title">
    <h2 id="add-title">Add storage account</h2>

    <label>Storage type
      <select bind:value={kind} disabled={busy}>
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

    <label>Display name
      <input bind:value={displayName} placeholder="e.g. Production" disabled={busy} />
    </label>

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
      {@render entraIds()}
      <p class="hint">
        Your browser opens to sign in. The app registration needs the Microsoft Graph delegated permission
        Files.ReadWrite.All.
      </p>
    {:else if kind === "sharepoint"}
      <label>Site address
        <input bind:value={siteUrl} placeholder="https://contoso.sharepoint.com/sites/Team" disabled={busy} />
      </label>
      {@render entraIds()}
      <p class="hint">
        Your browser opens to sign in. The app registration needs the Microsoft Graph delegated permissions
        Files.ReadWrite.All and Sites.Read.All. The site's document libraries appear as its top-level folders.
      </p>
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
      <button type="button" class="secondary" onclick={oncancel} disabled={busy}>Cancel</button>
      <button type="submit" disabled={!canSubmit}>
        {busy ? (usesEntra ? "Waiting for sign-in…" : "Connecting…") : "Add account"}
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
