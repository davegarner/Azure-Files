<script lang="ts" generics="D extends Difference">
  // Differences between two folders, by kind, to tick. Files that are only in
  // the destination are shown without a box: nothing is done about them.
  import type { Difference, DifferenceKind } from "$lib/api";
  import { formatDate, formatSize } from "$lib/shared/format";

  let { groups, ticked = $bindable(), disabled = false }: {
    groups: { kind: DifferenceKind; title: string; hint?: string; items: D[] }[];
    ticked: ReadonlySet<D>;
    disabled?: boolean;
  } = $props();

  /** Rows drawn per group; ticking a group covers all of it. */
  const SHOWN = 250;

  function tick(items: D[], on: boolean) {
    const next = new Set(ticked);
    for (const d of items) on ? next.add(d) : next.delete(d);
    ticked = next;
  }
</script>

<div class="groups">
  {#each groups as g (g.kind)}
    {@const on = g.items.filter((d) => ticked.has(d)).length}
    <section aria-label={g.title}>
      <h3>
        {#if g.kind === "extra"}
          {g.title} ({g.items.length.toLocaleString()})
        {:else}
          <label>
            <input type="checkbox" checked={on === g.items.length} indeterminate={on > 0 && on < g.items.length}
              {disabled} onchange={(e) => tick(g.items, e.currentTarget.checked)} />
            {g.title} ({g.items.length.toLocaleString()})
          </label>
        {/if}
        <span class="muted">{g.hint ?? ""}</span>
      </h3>
      <ul>
        {#each g.items.slice(0, SHOWN) as d (d.path)}
          <li>
            <label title={d.path}>
              {#if g.kind !== "extra"}
                <input type="checkbox" checked={ticked.has(d)} {disabled} onchange={(e) => tick([d], e.currentTarget.checked)} />
              {/if}
              <span class="name">{d.path}</span>
            </label>
            <span class="muted facts">
              {#if g.kind === "size"}
                {formatSize(d.source?.size ?? 0)}, there {formatSize(d.dest?.size ?? 0)}
              {:else if g.kind === "newer"}
                {formatDate(d.source?.lastModifiedMs)}, there {formatDate(d.dest?.lastModifiedMs)}
              {:else if g.kind === "conflict"}
                {formatSize(d.source?.size ?? 0)}, there {formatSize(d.dest?.size ?? 0)} from {formatDate(d.dest?.lastModifiedMs) || "an unknown date"}
              {:else}
                {formatSize((d.source ?? d.dest)?.size ?? 0)}
              {/if}
            </span>
          </li>
        {/each}
      </ul>
      {#if g.items.length > SHOWN}<p class="muted">and {(g.items.length - SHOWN).toLocaleString()} more</p>{/if}
    </section>
  {/each}
</div>

<style>
  .groups {
    display: flex;
    flex-direction: column;
    gap: 12px;
    max-height: 45vh;
    overflow-y: auto;
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 10px 12px;
  }
  h3 {
    margin: 0 0 4px;
    font-size: 0.95rem;
    display: flex;
    gap: 10px;
    align-items: baseline;
  }
  h3 .muted {
    font-weight: 400;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
    font-size: 0.9rem;
  }
  li {
    display: flex;
    gap: 12px;
    justify-content: space-between;
    padding: 2px 0;
  }
  label {
    display: flex;
    gap: 6px;
    align-items: center;
    min-width: 0;
  }
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .facts {
    flex: none;
  }
</style>
