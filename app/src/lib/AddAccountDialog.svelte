<script lang="ts">
  import { api, toError, type Account } from "./api";

  let { onadded, oncancel }: { onadded: (a: Account) => void; oncancel: () => void } = $props();

  // Entra app registration IDs are remembered between additions (not secret).
  const LAST_TENANT = "lastTenantId";
  const LAST_CLIENT = "lastClientId";

  let mode = $state<"entra" | "connection_string" | "s3">("entra");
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

  let busy = $state(false);
  let error = $state("");

  const canSubmit = $derived(
    !busy &&
      displayName.trim() !== "" &&
      (mode === "connection_string"
        ? connectionString.trim() !== ""
        : mode === "s3"
          ? accessKeyId.trim() !== "" && secretAccessKey.trim() !== ""
          : accountName.trim() !== "" && tenantId.trim() !== "" && clientId.trim() !== ""),
  );

  async function submit(event: Event) {
    event.preventDefault();
    busy = true;
    error = "";
    try {
      let account: Account;
      if (mode === "connection_string") {
        account = await api.addConnectionStringAccount(displayName, connectionString);
      } else if (mode === "s3") {
        account = await api.addS3Account(
          displayName,
          accessKeyId,
          secretAccessKey,
          region,
          endpoint.trim() || null,
          bucket.trim() || null,
        );
      } else {
        account = await api.addEntraAccount(displayName, accountName, tenantId, clientId);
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

<div class="backdrop" role="presentation">
  <form class="dialog" onsubmit={submit} aria-labelledby="add-title">
    <h2 id="add-title">Add storage account</h2>

    <div class="tabs" role="tablist">
      <button type="button" role="tab" aria-selected={mode === "entra"} class:active={mode === "entra"}
        onclick={() => (mode = "entra")} disabled={busy}>Microsoft Entra ID</button>
      <button type="button" role="tab" aria-selected={mode === "connection_string"}
        class:active={mode === "connection_string"} onclick={() => (mode = "connection_string")} disabled={busy}
        >Account key / connection string</button>
      <button type="button" role="tab" aria-selected={mode === "s3"} class:active={mode === "s3"}
        onclick={() => (mode = "s3")} disabled={busy}>Amazon S3</button>
    </div>

    <label>Display name
      <input bind:value={displayName} placeholder="e.g. Production" disabled={busy} />
    </label>

    {#if mode === "entra"}
      <label>Storage account name
        <input bind:value={accountName} placeholder="mystorageaccount" disabled={busy} />
      </label>
      <label>Tenant ID
        <input bind:value={tenantId} placeholder="00000000-0000-0000-0000-000000000000" disabled={busy} />
      </label>
      <label>Client (application) ID
        <input bind:value={clientId} placeholder="00000000-0000-0000-0000-000000000000" disabled={busy} />
      </label>
      <p class="hint">Your browser opens to sign in. You need a Storage Blob Data role on the account.</p>
    {:else if mode === "s3"}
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
        {busy ? (mode === "entra" ? "Waiting for sign-in…" : "Connecting…") : "Add account"}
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
