<script lang="ts">
  // One-way sync of a folder on this computer and one in an account: check,
  // look at what would be transferred, then queue it. Nothing is ever deleted.
  import { onDestroy, onMount } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import { api, toError, type DifferenceKind, type SyncDirection, type SyncPlan, type SyncStep, type TransferItem } from "$lib/api";
  import Dialog from "$lib/shared/Dialog.svelte";
  import { formatDate, formatSize, plural } from "$lib/shared/format";
  import type { PaneLocation } from "$lib/shared/panes.svelte";
  import { findSync, forgetSync, rememberSync, syncs, type SyncPair } from "$lib/shared/syncs.svelte";
  import DifferenceList from "./DifferenceList.svelte";

  let { here, onclose }: { here: PaneLocation; onclose: () => void } = $props();

  const GROUPS: { kind: DifferenceKind; title: string; hint?: string }[] = [
    { kind: "missing", title: "New" },
    { kind: "size", title: "Changed", hint: "replaces the file there" },
    { kind: "newer", title: "Changed, same size", hint: "replaces the file there" },
    { kind: "conflict", title: "Changed there last", hint: "syncing would undo that change" },
    { kind: "extra", title: "Only there", hint: "left alone" },
  ];
  /** Skipped files listed; the rest are counted. */
  const SKIPPED_SHOWN = 100;

  const same = (a: PaneLocation, b: PaneLocation) =>
    a.accountId === b.accountId && a.container === b.container && a.prefix === b.prefix;

  // The folder open in the pane, with what it was synced with the last time.
  // svelte-ignore state_referenced_locally
  const last = syncs.pairs.find((p) => same(p, here));
  // svelte-ignore state_referenced_locally
  let place = $state.raw<PaneLocation>(here);
  let dir = $state(last?.dir ?? "");
  let direction = $state<SyncDirection>(last?.direction ?? "up");

  let names = $state<Record<string, string>>({});
  // Raw: there can be very many, and they are only ever replaced as a whole.
  let plan = $state.raw<SyncPlan | null>(null);
  let ticked = $state.raw<ReadonlySet<SyncStep>>(new Set());
  /** Files of the plan left out because their transfer is still to finish. */
  let underWay = $state(0);
  /** These folders were synced the other way the last time. */
  let turned = $state(false);
  let checking = $state(false);
  let queueing = $state(false);
  let found = $state(0);
  let notice = $state("");
  let error = $state("");

  const groups = $derived(
    GROUPS.map((g) => ({ ...g, items: plan?.steps.filter((s) => s.kind === g.kind) ?? [] })).filter((g) => g.items.length > 0),
  );
  const toSend = $derived(plan?.steps.filter((s) => s.kind !== "extra").length ?? 0);
  const bytes = $derived([...ticked].reduce((sum, s) => sum + (s.source?.size ?? 0), 0));
  const replaced = $derived([...ticked].filter((s) => s.dest).length);
  const nameOf = (l: PaneLocation) => `${names[l.accountId] ? `${names[l.accountId]} › ` : ""}${l.container}/${l.prefix}`;

  /** What was found is about other folders or the other way. */
  function reset() {
    plan = null;
    ticked = new Set();
    notice = error = "";
  }

  async function choose() {
    const r = await open({ multiple: false, directory: true, title: "Folder on this computer", defaultPath: dir || undefined });
    if (typeof r !== "string") return;
    reset();
    dir = r;
    direction = findSync({ ...place, dir })?.direction ?? direction;
  }

  function use(p: SyncPair) {
    place = { accountId: p.accountId, container: p.container, prefix: p.prefix };
    dir = p.dir;
    direction = p.direction;
    void check(); // reports its own errors
  }

  /** Transfers of this kind still to finish; a second one would only repeat them. */
  async function unfinished(): Promise<Set<string>> {
    const kind = direction === "up" ? "upload" : "download";
    const all = await api.listTransfers();
    const open = all.filter(
      (t) =>
        t.kind === kind && t.accountId === place.accountId && t.container === place.container &&
        (t.status === "queued" || t.status === "running" || t.status === "paused"),
    );
    return new Set(open.map((t) => key(t)));
  }
  const key = (t: { blobName: string; localPath: string }) => `${t.blobName}\n${t.localPath}`;

  async function check() {
    reset();
    checking = true;
    found = underWay = 0;
    try {
      // Asked first: one that finishes meanwhile is then found to be the same.
      const pending = await unfinished();
      const p = await api.planSync(dir, place, direction);
      if (!p) return void (notice = "Stopped.");
      const steps = p.steps.filter((s) => !s.item || !pending.has(key(s.item)));
      underWay = p.steps.length - steps.length;
      const before = findSync({ ...place, dir });
      turned = before !== undefined && before.direction !== direction;
      plan = { ...p, steps };
      // A copy is younger than its original, so after a change of direction
      // every copy looks as if it had been changed.
      ticked = new Set(steps.filter((s) => s.kind === "missing" || s.kind === "size" || (s.kind === "newer" && !turned)));
    } catch (e) {
      const err = toError(e);
      error = err.code === "sign_in_required" ? `${err.message}\nOpen that account in a pane to sign in, then check again.` : err.message;
    } finally {
      checking = false;
    }
  }

  async function sync() {
    const items = [...ticked].map((s) => s.item).filter((i): i is TransferItem => i !== null);
    queueing = true;
    notice = error = "";
    try {
      await api.startTransfers(direction === "up" ? "upload" : "download", place.accountId, place.container, items);
      rememberSync({ ...place, dir, direction, lastMs: Date.now() });
      reset();
      notice = `${plural(items.length, "file")} queued for ${direction === "up" ? "upload" : "download"}. See Transfers for progress.`;
    } catch (e) {
      error = toError(e).message;
    } finally {
      queueing = false;
    }
  }

  onMount(() => {
    const off = api.onSyncProgress((n) => (found = n));
    api.listAccounts().then(
      (all) => (names = Object.fromEntries(all.map((a) => [a.id, a.displayName]))),
      () => {}, // the folder is shown without the account
    );
    return () => void off.then((f) => f());
  });
  onDestroy(() => {
    if (checking) void api.stopSync();
  });
</script>

<Dialog title="Sync a folder" width={760} {onclose}>
  <dl>
    <dt>On this computer</dt>
    <dd>
      <span class="path">{dir || "No folder chosen"}</span>
      <button class="secondary small" onclick={choose} disabled={checking || queueing}>Choose…</button>
    </dd>
    <dt>In storage</dt>
    <dd><span class="path">{nameOf(place)}</span></dd>
  </dl>

  <fieldset disabled={checking || queueing}>
    <legend class="muted">Direction</legend>
    <label><input type="radio" value="up" bind:group={direction} onchange={reset} /> Upload changes from this computer</label>
    <label><input type="radio" value="down" bind:group={direction} onchange={reset} /> Download changes to this computer</label>
  </fieldset>
  <p class="muted">
    Goes one way, subfolders included, and never deletes anything. You see what would be transferred first. It goes by names,
    sizes and dates; what is inside the files is not compared.
  </p>

  {#if checking}
    <p role="status">Checking… {plural(found, "file")} found</p>
  {:else if plan}
    <p>
      {toSend === 0 ? (underWay > 0 ? "Nothing more to transfer" : "Up to date") : `${plural(toSend, "file")} new or different`}: {plural(plan.same, "file")} the same.
      {#if underWay > 0}{plural(underWay, "file")} still in Transfers from before.{/if}
    </p>
    {#if turned && plan.steps.some((s) => s.kind === "newer")}
      <p class="muted">
        You synced these folders the other way the last time, which makes the copies look newer. Files that differ only in
        their date are therefore not ticked.
      </p>
    {/if}
    {#if groups.length > 0}
      <DifferenceList {groups} bind:ticked disabled={queueing} />
    {/if}
    {#if plan.skipped.length > 0}
      <details>
        <summary>{plural(plan.skipped.length, "item")} can't be synced</summary>
        <ul>
          {#each plan.skipped.slice(0, SKIPPED_SHOWN) as s, i (i)}
            <li>{s.path} <span class="muted">{s.reason}</span></li>
          {/each}
        </ul>
        {#if plan.skipped.length > SKIPPED_SHOWN}
          <p class="muted">and {(plan.skipped.length - SKIPPED_SHOWN).toLocaleString()} more</p>
        {/if}
      </details>
    {/if}
    {#if ticked.size > 0}
      <p class="muted">
        {plural(ticked.size, "file")} selected, {formatSize(bytes)}{replaced > 0 ? `. ${plural(replaced, "file")} there will be replaced.` : ""}
      </p>
    {/if}
  {:else if syncs.pairs.length > 0}
    <section aria-label="Synced before">
      <h3>Synced before</h3>
      <ul class="pairs">
        {#each syncs.pairs as p (`${p.dir}\n${p.accountId}\n${p.container}/${p.prefix}`)}
          <li>
            <span class="pair">
              <span class="path">{p.dir} {p.direction === "up" ? "→" : "←"} {nameOf(p)}</span>
              <span class="muted">Last {p.direction === "up" ? "uploaded" : "downloaded"} {formatDate(p.lastMs)}</span>
            </span>
            <button class="secondary small" onclick={() => use(p)}>Check</button>
            <button class="secondary small" onclick={() => forgetSync(p)} title="Take it off this list; no files are deleted">Remove</button>
          </li>
        {/each}
      </ul>
    </section>
  {/if}
  {#if notice}<p role="status">{notice}</p>{/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}

  {#snippet actions()}
    <button class="secondary" onclick={onclose}>Close</button>
    {#if checking}
      <button class="secondary" onclick={() => void api.stopSync()}>Stop</button>
    {:else if plan && toSend > 0}
      <button onclick={sync} disabled={queueing || ticked.size === 0}>
        {ticked.size === 0 ? "Sync" : `${direction === "up" ? "Upload" : "Download"} ${plural(ticked.size, "file")}`}
      </button>
    {:else}
      <button onclick={check} disabled={!dir}>{plan ? "Check again" : "Check"}</button>
    {/if}
  {/snippet}
</Dialog>

<style>
  dl {
    margin: 0;
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 6px 10px;
    align-items: center;
  }
  dt {
    color: var(--muted);
  }
  dd {
    margin: 0;
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
  }
  .path {
    overflow-wrap: anywhere;
  }
  fieldset {
    border: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-wrap: wrap;
    gap: 6px 18px;
  }
  legend {
    padding: 0 0 4px;
  }
  fieldset label {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  h3 {
    margin: 0 0 4px;
    font-size: 0.95rem;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
    font-size: 0.9rem;
  }
  .pairs,
  details ul {
    max-height: 30vh;
    overflow-y: auto;
  }
  details li {
    overflow-wrap: anywhere;
    padding: 2px 0;
  }
  .pairs li {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 0;
    border-top: 1px solid var(--border);
  }
  .pair {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .small {
    font-size: 0.8rem;
    flex: none;
  }
</style>
