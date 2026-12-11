<script lang="ts">
  import { untrack } from "svelte";
  // Single text-input dialog. `onsubmit` returns an error message to show,
  // or nothing on success (the parent then closes the dialog).
  let {
    title,
    label,
    initial = "",
    placeholder = "",
    confirmText = "OK",
    danger = false,
    mustEqual = null,
    hint = "",
    onsubmit,
    oncancel,
  }: {
    title: string;
    label: string;
    initial?: string;
    placeholder?: string;
    confirmText?: string;
    danger?: boolean;
    /** When set, the input must exactly equal this (typed confirmation). */
    mustEqual?: string | null;
    hint?: string;
    onsubmit: (value: string) => Promise<string | void> | string | void;
    oncancel: () => void;
  } = $props();

  // The dialog is created fresh each time, so only the initial value matters.
  let value = $state(untrack(() => initial));
  let error = $state("");
  let busy = $state(false);
  let input: HTMLInputElement | undefined = $state();

  const ok = $derived(value.trim() !== "" && (mustEqual === null || value === mustEqual));

  $effect(() => {
    input?.focus();
    // Select the name part (before the extension) for renames.
    const dot = initial.lastIndexOf(".");
    input?.setSelectionRange(0, dot > 0 ? dot : initial.length);
  });

  async function submit(event: Event) {
    event.preventDefault();
    if (!ok || busy) return;
    busy = true;
    error = "";
    try {
      const msg = await onsubmit(value.trim());
      if (msg) error = msg;
    } finally {
      busy = false;
    }
  }
</script>

<div class="backdrop" role="presentation">
  <form class="dialog" onsubmit={submit} aria-labelledby="prompt-title">
    <h2 id="prompt-title">{title}</h2>
    {#if hint}<p class="hint">{hint}</p>{/if}
    <label>{label}
      <input bind:this={input} bind:value {placeholder} disabled={busy} autocomplete="off" spellcheck="false"
        onkeydown={(e) => e.key === "Escape" && oncancel()} />
    </label>
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    <div class="actions">
      <button type="button" class="secondary" onclick={oncancel} disabled={busy}>Cancel</button>
      <button type="submit" class:danger disabled={!ok || busy}>{busy ? "Working…" : confirmText}</button>
    </div>
  </form>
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
    width: min(460px, calc(100vw - 32px));
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 20px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    box-shadow: 0 12px 40px rgb(0 0 0 / 25%);
  }
  h2 {
    margin: 0;
    font-size: 1.1rem;
  }
  .hint {
    margin: 0;
    color: var(--muted);
    font-size: 0.9rem;
  }
  label {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 0.9rem;
  }
  .error {
    margin: 0;
    color: var(--danger);
    white-space: pre-wrap;
    font-size: 0.9rem;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
