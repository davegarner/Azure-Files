<script lang="ts">
  // Bottom panel: live transfer queue with progress, speed, pause, cancel and retry.
  import { onDestroy, onMount } from "svelte";
  import { api, type TransferInfo } from "$lib/api";
  import { formatSize as fmt } from "$lib/shared/format";

  let { oncompleted }: { oncompleted?: (t: TransferInfo) => void } = $props();

  // Latest state per transfer, kept outside the reactive graph: progress events
  // arrive many times a second per running job, so they are folded into
  // `pending` and applied to `list` at most once per animation frame.
  const latest = new Map<number, TransferInfo>();
  const pending = new Map<number, TransferInfo>();
  let frame = 0;
  // Newest first. Replaced (not mutated) on each flush so unchanged rows keep
  // their identity and Svelte only re-renders the rows that moved.
  let list = $state.raw<TransferInfo[]>([]);
  let expanded = $state(true);
  // Speed estimate per transfer: last (done, timeMs) sample.
  const samples = new Map<number, { done: number; at: number; bps: number }>();
  let unlisten: (() => void) | null = null;
  let destroyed = false;

  const active = $derived(list.filter(isLive).length);
  const paused = $derived(list.filter((t) => t.status === "paused").length);
  const finished = $derived(list.length - active - paused);

  function isLive(t: TransferInfo) {
    return t.status === "queued" || t.status === "running";
  }
  function isFinished(t: TransferInfo) {
    return !isLive(t) && t.status !== "paused";
  }
  // Copies between accounts and earlier versions can only start over.
  function canPause(t: TransferInfo) {
    return isLive(t) && t.kind !== "copy" && !t.version;
  }

  function apply(t: TransferInfo) {
    const prev = latest.get(t.id);
    const now = performance.now();
    const s = samples.get(t.id);
    if (t.status === "running" && s && now > s.at) {
      const inst = ((t.done - s.done) * 1000) / (now - s.at);
      samples.set(t.id, { done: t.done, at: now, bps: s.bps ? s.bps * 0.7 + inst * 0.3 : inst });
    } else {
      samples.set(t.id, { done: t.done, at: now, bps: 0 });
    }
    latest.set(t.id, t);
    pending.set(t.id, t);
    if (!frame) frame = requestAnimationFrame(flush);
    if (t.status === "completed" && prev?.status !== "completed") oncompleted?.(t);
    if (isLive(t)) expanded = true;
  }

  // Index of `id` in a newest-first list, or where it would be inserted.
  function slot(rows: TransferInfo[], id: number) {
    let lo = 0;
    let hi = rows.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (rows[mid].id > id) lo = mid + 1;
      else hi = mid;
    }
    return lo;
  }

  function flush() {
    frame = 0;
    if (destroyed || pending.size === 0) return;
    const next = list.slice();
    for (const t of pending.values()) {
      const i = slot(next, t.id);
      if (next[i]?.id === t.id) next[i] = t;
      else next.splice(i, 0, t);
    }
    pending.clear();
    list = next;
  }

  onMount(async () => {
    const stop = await api.onTransferUpdate(apply);
    if (destroyed) return stop();
    unlisten = stop;
    const initial = await api.listTransfers();
    if (!destroyed) for (const t of initial) apply(t);
  });
  onDestroy(() => {
    destroyed = true;
    unlisten?.();
    if (frame) cancelAnimationFrame(frame);
  });

  async function clearFinished() {
    await api.clearFinished();
    flush();
    list = list.filter((t) => !isFinished(t));
    for (const id of latest.keys()) {
      if (!isFinished(latest.get(id)!)) continue;
      // Speed samples of cleared transfers are never needed again.
      latest.delete(id);
      samples.delete(id);
    }
  }

  function leaf(name: string) {
    return name.slice(name.lastIndexOf("/") + 1) || name;
  }
  function route(t: TransferInfo) {
    const remote = `${t.container}/${t.blobName}`;
    if (t.source) return `${t.source.container}/${t.source.blobName} → ${remote}`;
    if (t.version) return `${remote} (earlier version) → ${t.localPath}`;
    return t.kind === "upload" ? `${t.localPath} → ${remote}` : `${remote} → ${t.localPath}`;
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
        {#if paused > 0}<span class="badge">{paused} paused</span>{/if}
      </button>
      <span class="actions">
        {#if paused > 0}<button class="secondary small" onclick={() => api.resumeAllTransfers()}>Resume all</button>{/if}
        {#if finished > 0}<button class="secondary small" onclick={clearFinished}>Clear finished</button>{/if}
      </span>
    </header>
    {#if expanded}
      <ul>
        {#each list as t (t.id)}
          <li class={t.status}>
            <span class="dir" title={t.source?.remove ? "move" : t.kind}>{t.kind === "upload" ? "↑" : t.kind === "download" ? "↓" : "⇄"}</span>
            <div class="main">
              <div class="line">
                <span class="name" title={route(t)}>{leaf(t.blobName)}</span>
                <span class="meta">
                  {#if t.status === "running" && t.waiting}
                    Connection lost, trying again · {fmt(t.done)} / {fmt(t.total)}
                  {:else if t.status === "running"}
                    {fmt(t.done)} / {fmt(t.total)} · {fmt(samples.get(t.id)?.bps ?? 0)}/s
                  {:else if t.status === "queued"}
                    Queued · {fmt(t.total)}
                  {:else if t.status === "paused"}
                    Paused · {fmt(t.done)} / {fmt(t.total)}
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
            <span class="actions">
              {#if canPause(t)}
                <button class="secondary small" onclick={() => api.pauseTransfer(t.id)}>Pause</button>
              {/if}
              {#if t.status !== "completed" && !isLive(t)}
                <button class="secondary small" onclick={() => api.retryTransfer(t.id)}>
                  {t.status === "paused" || t.resumable ? "Resume" : "Retry"}
                </button>
              {/if}
              {#if isLive(t) || t.status === "paused"}
                <button class="secondary small" onclick={() => api.cancelTransfer(t.id)}>Cancel</button>
              {/if}
            </span>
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
  .actions {
    display: flex;
    gap: 6px;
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
  .cancelled .bar div,
  .paused .bar div {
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
