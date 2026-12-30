<script lang="ts">
  // The frame of a dialog: backdrop, title, Escape to close, and a row of
  // buttons at the bottom.
  import { onMount, type Snippet } from "svelte";

  let { title, width = 520, onclose, children, actions }: {
    title: string;
    width?: number;
    onclose: () => void;
    children: Snippet;
    actions: Snippet;
  } = $props();

  let box: HTMLDivElement | undefined = $state();
  // Focus inside, so Tab stays with the dialog.
  onMount(() => box?.focus());
</script>

<!-- On the window: focus is lost when the button that had it goes away. -->
<svelte:window onkeydown={(e) => e.key === "Escape" && onclose()} />

<div class="backdrop" role="presentation">
  <div bind:this={box} class="dialog" role="dialog" aria-modal="true" aria-label={title} tabindex="-1"
    style:width={`min(${width}px, calc(100vw - 32px))`}>
    <h2>{title}</h2>
    {@render children()}
    <div class="actions">{@render actions()}</div>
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
    max-height: calc(100vh - 64px);
    overflow-y: auto;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 20px;
    display: flex;
    flex-direction: column;
    gap: 12px;
    box-shadow: 0 12px 40px rgb(0 0 0 / 25%);
    outline: none;
  }
  h2 {
    margin: 0;
    font-size: 1.1rem;
    word-break: break-word;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
  .dialog :global(p) {
    margin: 0;
  }
  .dialog :global(.muted) {
    color: var(--muted);
    font-size: 0.9rem;
  }
  .dialog :global(.error) {
    color: var(--danger);
    white-space: pre-wrap;
    font-size: 0.9rem;
  }
</style>
