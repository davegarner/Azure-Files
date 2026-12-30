<script lang="ts">
  // Make a read-only link to one file (or folder, where the service can).
  import { api, type LinkRules, type ShareLink } from "$lib/api";
  import { copyField } from "$lib/shared/copyText";
  import Dialog from "$lib/shared/Dialog.svelte";
  import { formatDate } from "$lib/shared/format";
  import { leaf } from "$lib/shared/paths";

  let { accountId, container, name, rules, explain, onclose }: {
    accountId: string;
    container: string;
    /** A folder if it ends in "/". */
    name: string;
    rules: LinkRules;
    /** Message for a failure; undefined when it has been dealt with. */
    explain: (e: unknown) => string | undefined;
    onclose: () => void;
  } = $props();

  const HOUR = 3600;
  const DAY = 24 * HOUR;
  const LIFETIMES = [
    { secs: HOUR, label: "1 hour" },
    { secs: DAY, label: "1 day" },
    { secs: 7 * DAY, label: "7 days" },
    { secs: 30 * DAY, label: "30 days" },
    { secs: 90 * DAY, label: "90 days" },
  ];
  const lifetimes = $derived(LIFETIMES.filter((l) => rules.maxDays === null || l.secs <= rules.maxDays * DAY));

  let secs = $state(DAY);
  let organization = $state(false);
  let link = $state<ShareLink | null>(null);
  let busy = $state(false);
  let copied = $state(false);
  let error = $state("");
  let field: HTMLInputElement | undefined = $state();

  const isFolder = $derived(name.endsWith("/"));
  const who = $derived(organization ? "People in your organisation who have the link" : "Anyone with the link");

  async function create() {
    busy = true;
    error = "";
    try {
      link = await api.shareLink(accountId, container, name, secs, organization);
    } catch (e) {
      error = explain(e) ?? "";
    } finally {
      busy = false;
    }
  }

  async function copy() {
    if (!field) return;
    copied = await copyField(field);
    if (!copied) error = "Couldn't copy it. Select the link and copy it yourself.";
  }
</script>

<Dialog title={`Share “${leaf(name)}”`} {onclose}>
  {#if link}
    <input bind:this={field} class="link" readonly value={link.url} aria-label="Link" onfocus={(e) => e.currentTarget.select()} />
    <p>
      {who} can view and download {isFolder ? "this folder" : "this file"}{link.expiresMs === null ? "." : ` until ${formatDate(link.expiresMs)}.`}
    </p>
    {#if link.expiresMs === null}<p class="error">This link does not expire: the service kept no end date for it.</p>{/if}
    <p class="muted">{rules.cancelHint}</p>
  {:else}
    {#if rules.organization}
      <fieldset>
        <legend>Who can use it</legend>
        <label><input type="radio" name="who" checked={!organization} onchange={() => (organization = false)} /> Anyone with the link</label>
        <label><input type="radio" name="who" checked={organization} onchange={() => (organization = true)} /> Only people in my organisation</label>
      </fieldset>
    {:else}
      <p>Anyone with the link will be able to view and download this file, without signing in. They can't change it.</p>
    {/if}
    <label class="lifetime">Link works for
      <select bind:value={secs}>
        {#each lifetimes as l (l.secs)}<option value={l.secs}>{l.label}</option>{/each}
      </select>
    </label>
  {/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  {#snippet actions()}
    <button class="secondary" onclick={onclose}>{link ? "Done" : "Cancel"}</button>
    {#if link}
      <button onclick={copy}>{copied ? "Copied" : "Copy Link"}</button>
    {:else}
      <button onclick={create} disabled={busy}>{busy ? "Creating…" : "Create Link"}</button>
    {/if}
  {/snippet}
</Dialog>

<style>
  .link {
    width: 100%;
    box-sizing: border-box;
    user-select: text;
    -webkit-user-select: text;
  }
  fieldset {
    margin: 0;
    padding: 0;
    border: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  legend {
    margin-bottom: 6px;
    padding: 0;
    color: var(--muted);
    font-size: 0.9rem;
  }
  .lifetime {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  select {
    font: inherit;
    color: inherit;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 5px 8px;
  }
</style>
