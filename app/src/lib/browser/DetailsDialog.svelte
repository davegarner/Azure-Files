<script lang="ts">
  // Edit the headers, metadata and tags of one file, or of many at once.
  // Only what the user changes is sent.
  import { onMount } from "svelte";
  import { api, type BulkResult, type Details, type DetailsChange, type Headers } from "$lib/api";
  import Dialog from "$lib/shared/Dialog.svelte";
  import { plural } from "$lib/shared/format";
  import { leaf } from "$lib/shared/paths";

  let { accountId, container, blobs, folders, hint, explain, onsaved, onclose }: {
    accountId: string;
    container: string;
    blobs: string[];
    folders: string[];
    hint: string;
    /** Message for a failure; undefined when it has been dealt with. */
    explain: (e: unknown) => string | undefined;
    onsaved: (r: BulkResult) => void;
    onclose: () => void;
  } = $props();

  interface Row {
    name: string;
    value: string;
    /** Many files: take it off them. */
    remove: boolean;
  }

  const FIELDS: { key: keyof Headers; label: string; example: string }[] = [
    { key: "contentType", label: "Content type", example: "e.g. image/png" },
    { key: "cacheControl", label: "Cache control", example: "e.g. max-age=3600" },
    { key: "contentDisposition", label: "Content disposition", example: "e.g. attachment" },
    { key: "contentEncoding", label: "Content encoding", example: "e.g. gzip" },
    { key: "contentLanguage", label: "Content language", example: "e.g. en" },
  ];
  const TYPES = [
    "application/json", "application/octet-stream", "application/pdf", "application/xml", "application/zip", "audio/mpeg",
    "image/gif", "image/jpeg", "image/png", "image/svg+xml", "image/webp", "text/css", "text/csv", "text/html",
    "text/javascript", "text/markdown", "text/plain", "video/mp4",
  ];

  const one = $derived(blobs.length === 1 && folders.length === 0 ? blobs[0] : null);
  const what = $derived(
    [blobs.length ? plural(blobs.length, "file") : "", folders.length ? `everything in ${plural(folders.length, "folder")}` : ""]
      .filter(Boolean)
      .join(" and "),
  );

  /** One file: how it is now. */
  let now = $state.raw<Details | null>(null);
  let headers = $state<Record<keyof Headers, { value: string; remove: boolean }>>({
    contentType: { value: "", remove: false },
    cacheControl: { value: "", remove: false },
    contentDisposition: { value: "", remove: false },
    contentEncoding: { value: "", remove: false },
    contentLanguage: { value: "", remove: false },
  });
  let metadata = $state<Row[]>([]);
  let tags = $state<Row[]>([]);
  let busy = $state(false);
  let error = $state("");

  const ready = $derived(one === null || now !== null);
  const rowsOf = (all: Record<string, string>): Row[] =>
    Object.entries(all).map(([name, value]) => ({ name, value, remove: false }));

  onMount(async () => {
    if (one === null) return;
    try {
      const d = await api.getDetails(accountId, container, one);
      for (const { key } of FIELDS) headers[key].value = d.headers[key] ?? "";
      metadata = rowsOf(d.metadata);
      tags = rowsOf(d.tags ?? {});
      now = d;
    } catch (e) {
      error = explain(e) ?? "";
    }
  });

  /** What the rows change about `old`. Throws a message for the user. */
  function changes(rows: Row[], old: Record<string, string> | null, fold: boolean): Record<string, string | null> {
    const out: Record<string, string | null> = {};
    const seen = new Set<string>();
    for (const r of rows) {
      const name = fold ? r.name.trim().toLowerCase() : r.name.trim();
      if (!name) {
        if (r.value.trim()) throw `“${r.value.trim()}” needs a name.`;
        continue;
      }
      if (seen.has(name)) throw `“${name}” is there twice.`;
      seen.add(name);
      if (r.remove) out[name] = null;
      else if (old?.[name] !== r.value.trim()) out[name] = r.value.trim();
    }
    for (const name of Object.keys(old ?? {})) if (!seen.has(name)) out[name] = null;
    return out;
  }

  async function save() {
    const change: DetailsChange = { headers: {}, metadata: {}, tags: {} };
    error = "";
    try {
      for (const { key } of FIELDS) {
        const { value, remove } = headers[key];
        if (now ? value.trim() !== (now.headers[key] ?? "") : remove || value.trim()) change.headers[key] = remove ? "" : value.trim();
      }
      change.metadata = changes(metadata, now?.metadata ?? null, true);
      change.tags = changes(tags, now?.tags ?? null, false);
    } catch (message) {
      error = String(message);
      return;
    }
    if ([change.headers, change.metadata, change.tags].every((c) => Object.keys(c).length === 0)) {
      if (now) onclose();
      else error = "Fill in what to change.";
      return;
    }
    busy = true;
    try {
      const r = await api.setDetails(accountId, container, blobs, folders, change);
      // Nothing worked: keep what was typed.
      if (r.succeeded === 0 && r.failed.length > 0) error = r.failed[0].error;
      else onsaved(r);
    } catch (e) {
      error = explain(e) ?? "";
    } finally {
      busy = false;
    }
  }
</script>

{#snippet list(title: string, rows: Row[], item: string)}
  <section aria-label={title}>
    <h3>{title}</h3>
    {#each rows as r, i (r)}
      <div class="row">
        {#if !one}
          <select bind:value={r.remove} aria-label="What to do" disabled={busy}>
            <option value={false}>Set</option>
            <option value={true}>Remove</option>
          </select>
        {/if}
        <input type="text" bind:value={r.name} placeholder="Name" aria-label={`${title} name`} spellcheck="false" disabled={busy} />
        {#if !r.remove}
          <input type="text" bind:value={r.value} placeholder="Value" aria-label={`${title} value`} spellcheck="false" disabled={busy} />
        {/if}
        <button class="secondary" onclick={() => rows.splice(i, 1)} disabled={busy} aria-label={`Take out ${r.name || "this row"}`} title={one ? "Remove" : "Leave as it is"}>✕</button>
      </div>
    {/each}
    <div><button class="secondary" onclick={() => rows.push({ name: "", value: "", remove: false })} disabled={busy}>Add {item}</button></div>
  </section>
{/snippet}

<Dialog title={one ? `Details of “${leaf(one)}”` : "Edit details"} width={640} onclose={() => busy || onclose()}>
  {#if !one}
    <p>Changes {what}. Anything you leave empty stays as it is.</p>
  {/if}
  {#if ready}
    <div class="fields">
      {#each FIELDS as f (f.key)}
        <label for={`details-${f.key}`}>{f.label}</label>
        <div class="row">
          <input id={`details-${f.key}`} type="text" bind:value={headers[f.key].value} spellcheck="false"
            placeholder={one ? f.example : headers[f.key].remove ? "will be removed" : "leave as it is"}
            list={f.key === "contentType" ? "content-types" : undefined} disabled={busy || headers[f.key].remove} />
          {#if !one}
            <label class="check"><input type="checkbox" bind:checked={headers[f.key].remove} disabled={busy} /> Remove</label>
          {/if}
        </div>
      {/each}
    </div>
    <datalist id="content-types">{#each TYPES as t (t)}<option value={t}></option>{/each}</datalist>
    {@render list("Metadata", metadata, "metadata")}
    {#if now && !now.tags}
      <section>
        <h3>Tags</h3>
        <p class="muted">Not available for this file.</p>
        <details><summary class="muted">Why</summary><p class="muted">{now.noTagsReason}</p></details>
      </section>
    {:else}
      {@render list("Tags", tags, "tag")}
    {/if}
    <p class="muted">{hint}</p>
  {:else if !error}
    <p class="muted">Loading…</p>
  {/if}
  {#if busy}<p class="muted" role="status">Saving…</p>{/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  {#snippet actions()}
    <button class="secondary" onclick={onclose} disabled={busy}>Cancel</button>
    <button onclick={save} disabled={busy || !ready}>Save</button>
  {/snippet}
</Dialog>

<style>
  .fields {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 8px 12px;
    align-items: center;
  }
  section {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  h3 {
    margin: 4px 0 0;
    font-size: 0.95rem;
  }
  .row {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .row input[type="text"] {
    flex: 1;
    min-width: 0;
  }
  .check {
    display: flex;
    gap: 6px;
    align-items: center;
  }
</style>
