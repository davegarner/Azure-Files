<script lang="ts">
  // Rename the selected items by a rule, with a preview.
  import Dialog from "$lib/shared/Dialog.svelte";
  import { plural } from "$lib/shared/format";
  import { leaf } from "$lib/shared/paths";
  import { newNames, problems, type Rule } from "./newNames";

  let { keys, onsubmit, onclose }: {
    /** Blob names and folder prefixes, in the order they are numbered. */
    keys: string[];
    /** Returns the error to show, if any. */
    onsubmit: (names: { from: string; name: string }[]) => Promise<string | void>;
    onclose: () => void;
  } = $props();

  const SHOWN = 250;

  let kind = $state<Rule["kind"]>("replace");
  let find = $state("");
  let by = $state("");
  let matchCase = $state(true);
  let before = $state("");
  let after = $state("");
  let base = $state("");
  let start = $state("1");
  let busy = $state(false);
  let error = $state("");

  const rule = $derived<Rule>(
    kind === "replace" ? { kind, find, by, matchCase } : kind === "add" ? { kind, before, after } : { kind, base, start: start.trim() },
  );
  const names = $derived(newNames(keys, rule));
  const wrong = $derived(problems(keys, names));
  const bad = $derived(wrong.filter(Boolean).length);
  const changes = $derived(keys.flatMap((from, i) => (names[i].trim() !== leaf(from) ? [{ from, name: names[i].trim() }] : [])));

  $effect(() => {
    rule;
    error = "";
  });

  async function rename(e?: Event) {
    e?.preventDefault();
    if (busy || bad > 0 || changes.length === 0) return;
    busy = true;
    error = (await onsubmit(changes)) ?? "";
    busy = false;
  }
</script>

<Dialog title={`Rename ${plural(keys.length, "item")}`} width={680} onclose={() => busy || onclose()}>
  <form onsubmit={rename}>
    <div class="kinds" role="radiogroup" aria-label="How to rename">
      <label><input type="radio" value="replace" bind:group={kind} /> Replace text</label>
      <label><input type="radio" value="add" bind:group={kind} /> Add text</label>
      <label><input type="radio" value="number" bind:group={kind} /> Number them</label>
    </div>
    <div class="fields">
      {#if kind === "replace"}
        <label>Find <input type="text" bind:value={find} spellcheck="false" /></label>
        <label>Replace with <input type="text" bind:value={by} spellcheck="false" /></label>
        <label class="check"><input type="checkbox" bind:checked={matchCase} /> Match upper and lower case</label>
      {:else if kind === "add"}
        <label>Before the name <input type="text" bind:value={before} spellcheck="false" /></label>
        <label>After the name <input type="text" bind:value={after} spellcheck="false" /></label>
      {:else}
        <label>Name <input type="text" bind:value={base} placeholder="e.g. Photo " spellcheck="false" /></label>
        <label>Start at <input type="text" inputmode="numeric" bind:value={start} /></label>
      {/if}
    </div>
    <p class="muted">
      {kind === "number" ? "In the order they are listed. Start at 001 to get 001, 002 and so on. " : ""}File extensions stay as they are.
    </p>
    <!-- So Enter submits. -->
    <input type="submit" hidden />
  </form>

  <ul aria-label="Preview">
    {#each keys.slice(0, SHOWN) as k, i (k)}
      <li>
        <span class="old" title={k}>{leaf(k)}</span>
        <span aria-hidden="true">→</span>
        <span class="new" class:same={names[i].trim() === leaf(k)}>{names[i]}{#if wrong[i]}<span class="error">{" "}({wrong[i]})</span>{/if}</span>
      </li>
    {/each}
  </ul>
  {#if keys.length > SHOWN}<p class="muted">and {(keys.length - SHOWN).toLocaleString()} more</p>{/if}
  {#if bad > 0}<p class="error">{plural(bad, "name")} can't be used.</p>{/if}
  {#if busy}<p class="muted" role="status">Renaming…</p>{/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}

  {#snippet actions()}
    <button class="secondary" onclick={onclose} disabled={busy}>Cancel</button>
    <button onclick={rename} disabled={busy || bad > 0 || changes.length === 0}>
      {changes.length > 0 ? `Rename ${plural(changes.length, "item")}` : "Rename"}
    </button>
  {/snippet}
</Dialog>

<style>
  form {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .kinds,
  .fields {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 16px;
    align-items: end;
  }
  .kinds label,
  .check {
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .fields label:not(.check) {
    display: flex;
    flex-direction: column;
    gap: 4px;
    flex: 1 1 180px;
  }
  .check {
    flex-basis: 100%;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 8px 12px;
    max-height: 35vh;
    overflow-y: auto;
    border: 1px solid var(--border);
    border-radius: 6px;
    font-size: 0.9rem;
  }
  li {
    display: grid;
    grid-template-columns: 1fr auto 1fr;
    gap: 10px;
    padding: 2px 0;
  }
  .old,
  .new {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: pre;
  }
  .same,
  .old {
    color: var(--muted);
  }
</style>
