<script lang="ts">
  // Filters the folder while typing; Enter searches everything below it.
  import { plural } from "$lib/shared/format";
  import type { Listing } from "./listing.svelte";
  import type { Search } from "./search.svelte";

  let {
    container,
    listing,
    search,
    onclose,
  }: { container: string; listing: Listing; search: Search; onclose: () => void } = $props();

  let input = $state<HTMLInputElement | null>(null);
  let text = $state("");

  export function focus() {
    input?.focus();
    input?.select();
  }

  // The listing clears its filter when another folder is opened.
  $effect(() => {
    if (!listing.results) text = listing.filter;
  });

  function onkeydown(e: KeyboardEvent) {
    // During IME input Enter and Escape belong to the input method.
    if (e.isComposing) return;
    if (e.key === "Enter") {
      e.preventDefault();
      find(listing.prefix);
    } else if (e.key === "Escape") {
      e.preventDefault();
      if (listing.results) onclose();
      else if (text !== "") listing.setFilter("");
      else input?.blur();
    }
  }

  const find = (prefix: string) => {
    if (!listing.showDeleted) void search.start(text, prefix); // reports its own errors
  };
</script>

<div class="find">
  <input bind:this={input} bind:value={text} type="text" spellcheck="false" autocomplete="off" aria-label="Filter or search"
    placeholder="Filter this folder" oninput={() => !listing.results && listing.setFilter(text)} {onkeydown} />
  <button class="secondary small" onclick={() => find(listing.prefix)} disabled={text.trim() === "" || listing.showDeleted}
    title="Search by name in this folder and all folders below it (Enter). * and ? stand for any characters.">Search subfolders</button>
</div>

{#if search.current}
  <div class="results" role="status">
    <span>
      {search.running ? "Searching" : "Results"} for <strong>{search.current.query}</strong> in
      {container}/{search.current.prefix} · {plural(listing.blobs.length, "file")} found, {search.scanned.toLocaleString()} checked
      {#if search.incomplete === "limit"}· too many to show, try a longer name{/if}
      {#if search.incomplete === "stopped" || search.incomplete === "error"}· stopped early{/if}
      {#if search.stale}· may be out of date{/if}
    </span>
    <span class="buttons">
      {#if search.running}
        <button class="secondary small" onclick={search.stop}>Stop</button>
      {:else if search.stale || search.incomplete === "stopped" || search.incomplete === "error"}
        <button class="secondary small" onclick={search.again}>Search again</button>
      {/if}
      {#if search.current.prefix !== ""}
        <button class="secondary small" onclick={() => search.current && search.start(search.current.query, "")}>Search all of {container}</button>
      {/if}
      <button class="secondary small" onclick={onclose}>Close search</button>
    </span>
  </div>
{/if}

<style>
  .find {
    display: flex;
    gap: 6px;
    flex: 1 1 240px;
    min-width: 0;
    max-width: 480px;
  }
  input {
    flex: 1;
    min-width: 80px;
    padding: 4px 8px;
  }
  .find button {
    white-space: nowrap;
  }
  .results {
    order: 1;
    flex-basis: 100%;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 6px 10px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--panel);
    font-size: 0.85rem;
    overflow-wrap: anywhere;
  }
  .buttons {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
</style>
