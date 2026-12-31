<script lang="ts">
  // Path of the folder shown; each part opens (and takes drops for) its folder.
  import type { Crumb } from "$lib/shared/paths";

  let {
    top,
    container,
    prefix,
    crumbs,
    dropOver,
    favourite,
    onback,
    onopen,
    onfavourite,
  }: {
    /** What the list of containers is called. */
    top: string;
    container: string;
    prefix: string;
    crumbs: Crumb[];
    /** Folder an in-app drag would drop into, if it is in this pane. */
    dropOver: string | null;
    /** The folder shown is a favourite. */
    favourite: boolean;
    onback: () => void;
    onopen: (prefix: string) => void;
    onfavourite: () => void;
  } = $props();
</script>

<nav class="crumbs" aria-label="Path">
  <button class="link" onclick={onback}>{top}</button>
  <span class="sep">/</span>
  <button class="link" onclick={() => onopen("")} disabled={prefix === ""} data-drop-prefix=""
    class:drop-over={dropOver === ""}>{container}</button>
  {#each crumbs as c}
    <span class="sep">/</span>
    <button class="link" onclick={() => onopen(c.prefix)} disabled={c.prefix === prefix} data-drop-prefix={c.prefix}
      class:drop-over={dropOver === c.prefix}>{c.name}</button>
  {/each}
  <button class="star" class:on={favourite} onclick={onfavourite} aria-pressed={favourite} aria-label="Favourite"
    title={favourite ? "Remove this folder from favourites" : "Add this folder to favourites"}>{favourite ? "★" : "☆"}</button>
</nav>

<style>
  .crumbs {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px;
    margin: 12px 0 8px;
  }
  .sep {
    color: var(--muted);
    padding: 0 2px;
  }
  .link {
    background: none;
    border: none;
    padding: 2px 4px;
    color: var(--accent);
    text-align: left;
  }
  .star {
    background: none;
    border: none;
    padding: 2px 6px;
    color: var(--muted);
  }
  .star.on {
    color: #d99a00;
  }
  .link:disabled {
    color: var(--text);
    opacity: 1;
    font-weight: 600;
  }
  .link.drop-over {
    background: color-mix(in srgb, var(--accent) 22%, transparent);
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
</style>
