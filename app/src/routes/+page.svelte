<script lang="ts">
  // M0 smoke-test page: prove both auth paths work end to end.
  // Replaced by the real account/browser UI in M2/M3.
  import { invoke } from "@tauri-apps/api/core";

  let connectionString = $state("");
  let tenantId = $state("");
  let clientId = $state("");
  let account = $state("");

  let busy = $state(false);
  let containers = $state<string[] | null>(null);
  let error = $state("");

  async function run(cmd: string, args: Record<string, string>) {
    busy = true;
    error = "";
    containers = null;
    try {
      containers = await invoke<string[]>(cmd, args);
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }

  function viaKey(event: Event) {
    event.preventDefault();
    run("list_containers_conn", { connectionString });
  }

  function viaEntra(event: Event) {
    event.preventDefault();
    run("list_containers_entra", { tenantId, clientId, account });
  }
</script>

<main>
  <h1>Azure Blob Client</h1>
  <p class="muted">Connection test (M0). Nothing entered here is saved.</p>

  <section>
    <h2>Account key / connection string</h2>
    <form onsubmit={viaKey}>
      <input
        type="password"
        autocomplete="off"
        placeholder="DefaultEndpointsProtocol=https;AccountName=…;AccountKey=…"
        bind:value={connectionString}
      />
      <button type="submit" disabled={busy || connectionString.trim() === ""}>List containers</button>
    </form>
  </section>

  <section>
    <h2>Microsoft Entra ID</h2>
    <form onsubmit={viaEntra}>
      <input placeholder="Tenant ID" bind:value={tenantId} />
      <input placeholder="Client (application) ID" bind:value={clientId} />
      <input placeholder="Storage account name" bind:value={account} />
      <button type="submit" disabled={busy || !tenantId || !clientId || !account}>Sign in and list</button>
    </form>
  </section>

  {#if busy}<p>Working… (Entra opens your browser)</p>{/if}
  {#if error}<p class="error">{error}</p>{/if}
  {#if containers}
    <h3>{containers.length} container{containers.length === 1 ? "" : "s"}</h3>
    <ul>
      {#each containers as c}<li>{c}</li>{/each}
    </ul>
  {/if}
</main>

<style>
  :root {
    font-family: system-ui, -apple-system, "Segoe UI", sans-serif;
    font-size: 15px;
    color: #1b1b1f;
    background: #f7f7f8;
  }
  main {
    max-width: 720px;
    margin: 0 auto;
    padding: 24px;
  }
  h1 {
    margin-bottom: 0;
  }
  .muted {
    color: #666;
    margin-top: 4px;
  }
  section {
    background: #fff;
    border: 1px solid #e2e2e6;
    border-radius: 8px;
    padding: 12px 16px 16px;
    margin: 16px 0;
  }
  h2 {
    font-size: 1rem;
    margin: 4px 0 12px;
  }
  form {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  input {
    flex: 1 1 220px;
    padding: 6px 8px;
    border: 1px solid #c8c8d0;
    border-radius: 6px;
    font: inherit;
  }
  button {
    padding: 6px 14px;
    border-radius: 6px;
    border: 1px solid #0b5cad;
    background: #0f6cbd;
    color: #fff;
    font: inherit;
    cursor: pointer;
  }
  button:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .error {
    color: #b3261e;
    white-space: pre-wrap;
  }
  @media (prefers-color-scheme: dark) {
    :root {
      color: #ececf1;
      background: #1e1e22;
    }
    section {
      background: #26262b;
      border-color: #3a3a42;
    }
    input {
      background: #1e1e22;
      color: inherit;
      border-color: #4a4a52;
    }
    .muted {
      color: #9a9aa5;
    }
    .error {
      color: #ff8a80;
    }
  }
</style>
