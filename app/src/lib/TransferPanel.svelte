<script lang="ts">
  // Bottom panel: live transfer queue with progress, speed, cancel and retry.
  import { onDestroy, onMount } from "svelte";
  import { api, type TransferInfo } from "./api";

  let { oncompleted }: { oncompleted?: (t: TransferInfo) => void } = $props();

  let transfers = $state<Map<number, TransferInfo>>(new Map());
  let expanded = $state(true);
  // Speed estimate per transfer: last (done, timeMs) sample.
  const samples = new Map<number, { done: number; at: number; bps: number }>();
  let unlisten: (() => void) | null = null;

  const list = $derived([...transfers.values()].sort((a, b) => b.id - a.id));
  const active = $derived(list.filter((t) => t.status === "queued" || t.status === "running").length);
  const finished = $derived(list.length - active);

  function apply(t: TransferInfo) {
    const prev = transfers.get(t.id);
    const now = performance.now();
    const s = samples.get(t.id);
    if (t.status === "running" && s && now > s.at) {
      const inst = ((t.done - s.done) * 1000) / (now - s.at);
      samples.set(t.id, { done: t.done, at: now, bps: s.bps ? s.bps * 0.7 + inst * 0.3 : inst });
    } else {
      samples.set(t.id, { done: t.done, at: now, bps: 0 });
    }
    transfers.set(t.id, t);
    transfers = new Map(transfers);
    if (t.status === "completed" && prev?.status !== "completed") oncompleted?.(t);
    if (t.status !== "completed" && t.status !== "cancelled" && t.status !== "failed") expanded = true;
  }

  onMount(async () => {
    unlisten = await api.onTransferUpdate(apply);
    for (const t of await api.listTransfers()) apply(t);
  });
  onDestroy(() => unlisten?.());

  async function clearFinished() {
    await api.clearFinished();
    transfers = new Map([...transfers].filter(([, t]) => t.status === "queued" || t.status === "running"));
  }

  function leaf(name: string) {
    return name.slice(name.lastIndexOf("/") + 1) || name;
  }
  function fmt(n: number): string {
    if (n < 1024) return `${n} B`;
    const u = ["KB", "MB", "GB", "TB"];
    let v = n / 1024;
    let i = 0;
    while (v >= 1024 && i < u.length - 1) {
      v /= 1024;
      i++;
    }
    return `${v.toFixed(v < 10 ? 1 : 0)} ${u[i]}`;
  }
  function pct(t: TransferInfo) {
    return t.total > 0 ? Math.min(100, (t.done / t.total) * 100) : t.status === "completed" ? 100 : 0;
  }
</script>

{#if list.length > 0}
  <section class="panel" class:collapsed={!expanded}>
    <header>
      <button class="toggle" onclick={() => (expanded = !expanded)} aria-expanded={expanded}>
        {expanded ? "▾" : "▸"} Transfers
        {#if active > 0}<span class="badge">{active} active</span>{/if}
      </button>
      {#if finished > 0}<button class="secondary small" onclick={clearFinished}>Clear finished</button>{/if}
    </header>
    {#if expanded}
      <ul>
        {#each list as t (t.id)}
          <li class={t.status}>
            <span class="dir" title={t.kind}>{t.kind === "upload" ? "↑" : "↓"}</span>
            <div class="main">
              <div class="line">
                <span class="name" title={t.kind === "upload" ? `${t.localPath} → ${t.container}/${t.blobName}` : `${t.container}/${t.blobName} → ${t.localPath}`}>{leaf(t.blobName)}</span>
                <span class="meta">
                  {#if t.status === "running"}
                    {fmt(t.done)} / {fmt(t.total)} · {fmt(samples.get(t.id)?.bps ?? 0)}/s
                  {:else if t.status === "queued"}
                    Queued · {fmt(t.total)}
                  {:else if t.status === "completed"}
                    Done · {fmt(t.total)}
                  {:else if t.status === "cancelled"}
                    Cancelled
                  {:else}
                    Failed
                  {/if}
                </span>
              </div>
              <div class="bar"><div style="width: {pct(t)}%"></div></div>
              {#if t.error}<div class="error" title={t.error}>{t.error}</div>{/if}
            </div>
            {#if t.status === "queued" || t.status === "running"}
              <button class="secondary small" onclick={() => api.cancelTransfer(t.id)}>Cancel</button>
            {:else if t.status === "failed" || t.status === "cancelled"}
              <button class="secondary small" onclick={() => api.retryTransfer(t.id)}>Retry</button>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
  </section>
{/if}

<style>
  .panel {
    border-top: 1px solid var(--border);
    background: var(--panel);
    max-height: 40vh;
    display: flex;
    flex-direction: column;
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 6px 12px;
  }
  .toggle {
    background: none;
    border: none;
    color: var(--text);
    padding: 2px 4px;
    font-weight: 600;
  }
  .badge {
    margin-left: 6px;
    font-weight: 400;
    font-size: 0.8rem;
    color: var(--accent);
  }
  .small {
    padding: 2px 10px;
    font-size: 0.85rem;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0 12px 8px;
    overflow-y: auto;
  }
  li {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px 0;
    border-bottom: 1px solid var(--border);
  }
  li:last-child {
    border-bottom: none;
  }
  .dir {
    width: 16px;
    text-align: center;
    color: var(--muted);
  }
  .main {
    flex: 1;
    min-width: 0;
  }
  .line {
    display: flex;
    justify-content: space-between;
    gap: 12px;
  }
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .meta {
    color: var(--muted);
    font-size: 0.85rem;
    white-space: nowrap;
  }
  .bar {
    height: 4px;
    background: var(--border);
    border-radius: 2px;
    margin-top: 4px;
    overflow: hidden;
  }
  .bar div {
    height: 100%;
    background: var(--accent);
    transition: width 0.2s;
  }
  .completed .bar div {
    background: #2e9d52;
  }
  .failed .bar div {
    background: var(--danger);
  }
  .cancelled .bar div {
    background: var(--muted);
  }
  .error {
    color: var(--danger);
    font-size: 0.8rem;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
