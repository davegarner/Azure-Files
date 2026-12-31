<script lang="ts">
  // What one folder has that another lacks, and copying it over. Nothing is
  // ever deleted.
  import { onDestroy, onMount } from "svelte";
  import { api, toError, type Comparison, type Difference, type DifferenceKind } from "$lib/api";
  import Dialog from "$lib/shared/Dialog.svelte";
  import { formatSize, plural } from "$lib/shared/format";
  import { isLocal } from "$lib/shared/local";
  import { contentChanged, type PaneLocation } from "$lib/shared/panes.svelte";
  import DifferenceList from "./DifferenceList.svelte";

  let { here, there, onclose }: { here: PaneLocation; there: PaneLocation; onclose: () => void } = $props();

  const REPLACES = "copying replaces the file there";
  const GROUPS: { kind: DifferenceKind; title: string; hint?: string }[] = [
    { kind: "missing", title: "Missing there" },
    { kind: "size", title: "Different size", hint: REPLACES },
    { kind: "newer", title: "Changed here since", hint: REPLACES },
    { kind: "extra", title: "Only there", hint: "left alone; Swap to copy these" },
  ];
  /** Files per request, so there is progress and a way to stop. */
  const CHUNK = 40;

  let swapped = $state(false);
  const from = $derived(swapped ? there : here);
  const to = $derived(swapped ? here : there);

  let names = $state<Record<string, string>>({});
  // Raw: there can be very many, and they are only ever replaced as a whole.
  let result = $state.raw<Comparison | null>(null);
  let ticked = $state.raw<ReadonlySet<Difference>>(new Set());
  let comparing = $state(false);
  let found = $state(0);
  let copying = $state<{ done: number; total: number } | null>(null);
  let stopping = $state(false);
  let notice = $state("");
  let error = $state("");

  const groups = $derived(
    GROUPS.map((g) => ({ ...g, items: result?.differences.filter((d) => d.kind === g.kind) ?? [] })).filter((g) => g.items.length > 0),
  );
  const bytes = $derived([...ticked].reduce((sum, d) => sum + (d.source?.size ?? 0), 0));
  const replaced = $derived([...ticked].filter((d) => d.dest).length);
  /** Files can't be copied within this computer yet. */
  const onlyLooking = $derived(isLocal(from.accountId) && isLocal(to.accountId));
  const place = (l: PaneLocation) => `${names[l.accountId] ? `${names[l.accountId]} › ` : ""}${l.container}/${l.prefix}`;

  async function compare() {
    comparing = true;
    found = 0;
    result = null;
    ticked = new Set();
    notice = error = "";
    try {
      const r = await api.compareFolders(from, to);
      if (!r) return void (notice = "Stopped.");
      result = r;
      ticked = new Set(r.differences.filter((d) => d.kind === "missing"));
    } catch (e) {
      const err = toError(e);
      error = err.code === "sign_in_required" ? `${err.message}\nOpen that account in a pane to sign in, then compare again.` : err.message;
    } finally {
      comparing = false;
    }
  }

  function swap() {
    swapped = !swapped;
    void compare(); // reports its own errors
  }

  async function copy() {
    const items = [...ticked].map((d) => ({
      from: from.prefix + d.path,
      to: to.prefix + d.to,
      size: d.source?.size ?? 0,
      exists: d.dest !== null,
    }));
    copying = { done: 0, total: items.length };
    stopping = false;
    notice = error = "";
    try {
      if (from.accountId !== to.accountId) {
        await api.startBetweenAccounts(from, to.accountId, to.container, items, "copy");
        notice = `${plural(items.length, "file")} queued. See Transfers for progress.`;
      } else {
        await copyWithin(items);
      }
      result = null; // no longer true
    } catch (e) {
      error = toError(e).message;
    } finally {
      copying = null;
    }
  }

  /** In one account the service copies by itself. */
  async function copyWithin(items: { from: string; to: string; exists: boolean }[]) {
    let copied = 0;
    const failed: { name: string; error: string }[] = [];
    try {
      for (let i = 0; i < items.length && !stopping; i += CHUNK) {
        const r = await api.runPaste(from.accountId, from.container, to.container, items.slice(i, i + CHUNK), [], "copy");
        copied += r.succeeded;
        failed.push(...r.failed);
        copying = { done: Math.min(i + CHUNK, items.length), total: items.length };
      }
    } finally {
      contentChanged(to.accountId, to.container);
    }
    notice = `${stopping ? "Stopped. " : ""}Copied ${plural(copied, "file")}${failed.length ? `, ${failed.length} failed` : ""}.`;
    error = failed
      .slice(0, 5)
      .map((f) => `${f.name}: ${f.error}`)
      .join("\n");
  }

  /** Copying goes on until stopped, so the dialog stays to say how it went. */
  const close = () => copying || onclose();

  onMount(() => {
    const off = api.onCompareProgress((n) => (found = n));
    api.listAccounts().then(
      (all) => (names = Object.fromEntries(all.map((a) => [a.id, a.displayName]))),
      () => {}, // the folders are shown without the account
    );
    void compare(); // reports its own errors
    return () => void off.then((f) => f());
  });
  onDestroy(() => {
    if (comparing) void api.stopCompare();
  });
</script>

<Dialog title="Compare folders" width={760} onclose={close}>
  <div class="places">
    <dl>
      <dt>From</dt><dd>{place(from)}</dd>
      <dt>To</dt><dd>{place(to)}</dd>
    </dl>
    <button class="secondary" onclick={swap} disabled={comparing || copying !== null}>Swap</button>
  </div>
  <p class="muted">Goes by names, sizes and dates, subfolders included. What is inside the files is not compared.</p>

  {#if comparing}
    <p role="status">Comparing… {plural(found, "file")} found</p>
  {:else if result}
    <p>
      {#if result.differences.length === 0}
        No differences: {plural(result.same, "file")} the same.
      {:else}
        {plural(result.differences.length, "difference")}, {plural(result.same, "file")} the same.
      {/if}
    </p>
    {#if groups.length > 0}
      <DifferenceList {groups} bind:ticked disabled={copying !== null} />
    {/if}
  {/if}

  {#if copying}
    <p role="status">{stopping ? "Stopping…" : `Copying… ${copying.done.toLocaleString()} of ${copying.total.toLocaleString()}`}</p>
  {:else if ticked.size > 0 && result}
    <p class="muted">
      {plural(ticked.size, "file")} selected, {formatSize(bytes)}{replaced > 0 ? `. ${plural(replaced, "file")} there will be replaced.` : ""}
    </p>
  {/if}
  {#if notice}<p role="status">{notice}</p>{/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}

  {#snippet actions()}
    {#if copying}
      <button class="secondary" onclick={() => (stopping = true)} disabled={stopping}>Stop</button>
    {:else}
      <button class="secondary" onclick={onclose}>Close</button>
      {#if comparing}
        <button class="secondary" onclick={() => void api.stopCompare()}>Stop</button>
      {:else if result && onlyLooking}
        <button disabled title="Files can't be copied within this computer yet">Copy</button>
      {:else if result}
        <button onclick={copy} disabled={ticked.size === 0}>{ticked.size > 0 ? `Copy ${plural(ticked.size, "file")}` : "Copy"}</button>
      {:else}
        <button onclick={compare}>Compare again</button>
      {/if}
    {/if}
  {/snippet}
</Dialog>

<style>
  .places {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  dl {
    flex: 1;
    min-width: 0;
    margin: 0;
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 4px 10px;
  }
  dt {
    color: var(--muted);
  }
  dd {
    margin: 0;
    overflow-wrap: anywhere;
  }
</style>
