<script lang="ts">
  // What takes up the space in a folder or container. Folders in it can be
  // looked into without leaving the dialog.
  import { onDestroy, onMount, untrack } from "svelte";
  import { api, type Total, type Usage, type UsageGroups } from "$lib/api";
  import Dialog from "$lib/shared/Dialog.svelte";
  import { formatDate, formatSize, plural } from "$lib/shared/format";
  import { crumbsOf, leaf, parentOf } from "$lib/shared/paths";

  let {
    accountId,
    container,
    prefix,
    explain,
    onopen,
    onclose,
  }: {
    accountId: string;
    container: string;
    /** Folder to start with; "" for the container. */
    prefix: string;
    /** Text of an error to show here, if it is to be shown here. */
    explain: (e: unknown) => string | undefined;
    /** Show a folder in the pane. */
    onopen: (prefix: string) => void;
    onclose: () => void;
  } = $props();

  type Tab = "folders" | "types" | "tiers" | "largest";
  interface Row extends Total {
    key: string;
    label: string;
    /** Folder to look into. */
    into?: string;
  }

  let at = $state(untrack(() => prefix));
  let tab = $state<Tab>("folders");
  let usage = $state.raw<Usage | null>(null);
  let counting = $state(false);
  let soFar = $state<Total>({ files: 0, bytes: 0 });
  let error = $state("");
  /** Folders already counted, so going back is instant. */
  const counted = new Map<string, Usage>();
  let seq = 0;

  /** Only some accounts have tiers. */
  const hasTiers = $derived(usage?.tiers.list.some((g) => g.name !== "") ?? false);
  const tabs = $derived<{ id: Tab; label: string }[]>([
    { id: "folders", label: "Folders" },
    { id: "types", label: "File types" },
    ...(hasTiers ? [{ id: "tiers" as const, label: "Access tiers" }] : []),
    { id: "largest", label: "Largest files" },
  ]);
  const shownTab = $derived(tab === "tiers" && !hasTiers ? "folders" : tab);

  function rowsOf(groups: UsageGroups, more: string, row: (name: string) => Omit<Row, keyof Total | "key">): Row[] {
    const rows: Row[] = groups.list.map((g) => ({ key: `=${g.name}`, files: g.files, bytes: g.bytes, ...row(g.name) }));
    if (groups.more > 0) rows.push({ key: "more", label: `${groups.more.toLocaleString()} ${more}`, ...groups.rest });
    return rows;
  }

  const rows = $derived.by<Row[]>(() => {
    if (!usage) return [];
    if (shownTab === "types") return rowsOf(usage.types, "more types", (n) => ({ label: n ? `.${n}` : "No file type" }));
    if (shownTab === "tiers") return rowsOf(usage.tiers, "more tiers", (n) => ({ label: n || "No tier" }));
    return rowsOf(usage.folders, "smaller folders", (n) =>
      n ? { label: n, into: `${at}${n}/` } : { label: "Files not in a subfolder" },
    );
  });

  const percent = new Intl.NumberFormat(undefined, { style: "percent", maximumFractionDigits: 1 });
  const share = (bytes: number) => (usage && usage.total.bytes > 0 ? bytes / usage.total.bytes : 0);
  function shareText(bytes: number): string {
    const s = share(bytes);
    return s > 0 && s < 0.001 ? `< ${percent.format(0.001)}` : percent.format(s);
  }

  async function look(into: string, again = false) {
    const mine = ++seq;
    const wasCounting = counting;
    at = into;
    error = "";
    usage = again ? null : (counted.get(into) ?? null);
    counting = usage === null;
    if (usage) {
      if (wasCounting) void api.stopUsage();
      return;
    }
    soFar = { files: 0, bytes: 0 };
    try {
      const u = await api.folderUsage(accountId, container, into);
      if (u.complete) counted.set(into, u);
      if (mine === seq) usage = u;
    } catch (e) {
      if (mine === seq) error = explain(e) ?? "";
    } finally {
      if (mine === seq) counting = false;
    }
  }

  onMount(() => {
    const off = api.onUsageProgress((t) => (soFar = t));
    void look(at); // reports its own errors
    return () => void off.then((f) => f());
  });
  onDestroy(() => {
    seq++;
    if (counting) void api.stopUsage();
  });
</script>

<Dialog title="Storage breakdown" width={760} {onclose}>
  <nav aria-label="Folder">
    <button class="link" onclick={() => look("")} disabled={at === ""}>{container}</button>
    {#each crumbsOf(at) as c (c.prefix)}
      <span class="muted">/</span>
      <button class="link" onclick={() => look(c.prefix)} disabled={c.prefix === at}>{c.name}</button>
    {/each}
  </nav>

  {#if counting}
    <p role="status">Counting… {plural(soFar.files, "file")}, {formatSize(soFar.bytes)} so far</p>
  {:else if usage}
    <p class="total" role="status">
      <strong>{formatSize(usage.total.bytes)}</strong> in {plural(usage.total.files, "file")}{usage.complete ? "" : ". Stopped early, so this is only part of it."}
    </p>
    {#if usage.total.files > 0}
      <div class="tabs" role="group" aria-label="Break down by">
        {#each tabs as t (t.id)}
          <button class="secondary small" aria-pressed={shownTab === t.id} onclick={() => (tab = t.id)}>{t.label}</button>
        {/each}
      </div>
      <div class="scroll">
        {#if shownTab === "largest"}
          <table>
            <thead><tr><th>File</th><th class="num">Size</th><th>Modified</th></tr></thead>
            <tbody>
              {#each usage.largest as f (f.name)}
                <tr>
                  <td class="name" title={f.name}>
                    <button class="link" title={`${f.name}\nShow the folder it is in`} onclick={() => onopen(parentOf(f.name))}>{leaf(f.name)}</button>
                    <span class="muted">{parentOf(f.name).slice(at.length)}</span>
                  </td>
                  <td class="num">{formatSize(f.size)}</td>
                  <td class="muted">{formatDate(f.lastModifiedMs)}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        {:else}
          <table>
            <thead>
              <tr>
                <th>{tabs.find((t) => t.id === shownTab)?.label}</th>
                <th class="bar"><span class="hidden">Share of the total, drawn</span></th>
                <th class="num">Share</th><th class="num">Size</th><th class="num">Files</th>
              </tr>
            </thead>
            <tbody>
              {#each rows as r (r.key)}
                <tr title={`${r.label}: ${r.bytes.toLocaleString()} bytes in ${plural(r.files, "file")}`}>
                  <td class="name">
                    {#if r.into !== undefined}
                      {@const into = r.into}
                      <button class="link" onclick={() => look(into)}>{r.label}</button>
                    {:else}
                      <span class:muted={r.key === "=" || r.key === "more"}>{r.label}</span>
                    {/if}
                  </td>
                  <td class="bar" aria-hidden="true"><span class="track"><span class="fill" class:none={r.bytes === 0} style:width={`${share(r.bytes) * 100}%`}></span></span></td>
                  <td class="num">{shareText(r.bytes)}</td>
                  <td class="num">{formatSize(r.bytes)}</td>
                  <td class="num muted">{r.files.toLocaleString()}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        {/if}
      </div>
    {/if}
    <p class="muted">Counts files as they are now. Earlier versions, snapshots and deleted files that are still kept can take up more.</p>
  {/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}

  {#snippet actions()}
    <button class="secondary" onclick={onclose}>Close</button>
    {#if counting}
      <button class="secondary" onclick={() => void api.stopUsage()}>Stop</button>
    {:else}
      <button class="secondary" onclick={() => look(at, true)}>Count again</button>
      <button onclick={() => onopen(at)}>Show in pane</button>
    {/if}
  {/snippet}
</Dialog>

<style>
  nav {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px;
  }
  .link {
    background: none;
    border: none;
    padding: 2px 4px;
    color: var(--accent);
    text-align: left;
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    vertical-align: bottom;
  }
  nav .link:disabled {
    color: var(--text);
    opacity: 1;
    font-weight: 600;
  }
  .total strong {
    font-size: 1.3rem;
  }
  .tabs {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .tabs button[aria-pressed="true"] {
    background: color-mix(in srgb, var(--accent) 18%, transparent);
    border-color: var(--accent);
  }
  .scroll {
    max-height: 45vh;
    overflow-y: auto;
    border: 1px solid var(--border);
    border-radius: 6px;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    table-layout: fixed;
    font-size: 0.9rem;
  }
  th {
    position: sticky;
    top: 0;
    z-index: 1;
    background: var(--panel);
    color: var(--muted);
    font-weight: 600;
    font-size: 0.8rem;
  }
  th,
  td {
    padding: 5px 10px;
    text-align: left;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  th:not(:first-child) {
    width: 92px;
  }
  th.bar {
    width: 26%;
  }
  th:last-child:not(.num) {
    width: 170px;
  }
  tbody tr:hover {
    background: var(--bg);
  }
  .num {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .track {
    display: block;
    height: 8px;
    border-radius: 0 4px 4px 0;
    background: color-mix(in srgb, var(--text) 8%, transparent);
  }
  .fill {
    display: block;
    height: 100%;
    min-width: 2px;
    border-radius: 0 4px 4px 0;
    background: var(--accent);
  }
  .fill.none {
    min-width: 0;
  }
  .hidden {
    position: absolute;
    clip-path: inset(50%);
    width: 1px;
    height: 1px;
    overflow: hidden;
  }
</style>
