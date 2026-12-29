<script lang="ts">
  // Asks what to do when a transfer's destination already exists.
  import type { ConflictChoice } from "$lib/api";

  let {
    name,
    kind,
    remaining,
    onchoose,
  }: {
    /** File or blob name that already exists. */
    name: string;
    kind: "upload" | "download" | "rename" | "paste";
    /** Conflicts still to resolve after this one. */
    remaining: number;
    onchoose: (choice: ConflictChoice, applyToAll: boolean) => void;
  } = $props();

  let applyToAll = $state(false);
</script>

<div class="backdrop" role="presentation">
  <div class="dialog" role="alertdialog" aria-labelledby="conflict-title" aria-describedby="conflict-desc">
    <h2 id="conflict-title">{kind === "download" ? "File already exists" : "Blob already exists"}</h2>
    <p id="conflict-desc">
      <strong class="name">{name}</strong> already exists {kind === "download" ? "in the download folder" : "in this container"}.
    </p>
    {#if remaining > 0}
      <label class="all">
        <input type="checkbox" bind:checked={applyToAll} />
        Apply to all {remaining + 1} conflicts
      </label>
    {/if}
    <div class="actions">
      <button class="secondary" onclick={() => onchoose("cancel", false)}>Cancel all</button>
      <span class="spacer"></span>
      <button class="secondary" onclick={() => onchoose("skip", applyToAll)}>Skip</button>
      <button class="danger" onclick={() => onchoose("overwrite", applyToAll)}>Overwrite</button>
    </div>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgb(0 0 0 / 35%);
    display: grid;
    place-items: center;
    z-index: 20;
  }
  .dialog {
    width: min(480px, calc(100vw - 32px));
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 20px;
    box-shadow: 0 12px 40px rgb(0 0 0 / 25%);
  }
  h2 {
    margin: 0 0 8px;
    font-size: 1.1rem;
  }
  .name {
    word-break: break-all;
  }
  .all {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 12px 0 4px;
  }
  .actions {
    display: flex;
    gap: 8px;
    margin-top: 16px;
  }
  .spacer {
    flex: 1;
  }
</style>
