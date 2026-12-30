<script lang="ts">
  // Choose the access tier for the selection.
  import { untrack } from "svelte";
  import Dialog from "$lib/shared/Dialog.svelte";
  import { plural } from "$lib/shared/format";

  let { tiers, files, folders, current, onconfirm, onclose }: {
    tiers: string[];
    files: number;
    folders: number;
    /** The tier all selected files have now, if it is one and the same. */
    current: string | null;
    onconfirm: (tier: string) => void;
    onclose: () => void;
  } = $props();

  // Azure charges as if a file stayed this long, even if it leaves sooner.
  const ABOUT: Record<string, string> = {
    Hot: "For files used often. Dearest to keep, cheapest to read.",
    Cool: "For files rarely used. Meant to stay at least 30 days.",
    Cold: "For files hardly ever used. Meant to stay at least 90 days.",
    Archive: "Cheapest to keep, but files can't be opened until moved back, which can take up to 15 hours. Meant to stay at least 180 days.",
  };

  let chosen = $state(untrack(() => current));
  const what = $derived(
    [files ? plural(files, "file") : "", folders ? `everything in ${plural(folders, "folder")}` : ""].filter(Boolean).join(" and "),
  );
</script>

<Dialog title="Change access tier" {onclose}>
  <p>Move {what} to:</p>
  <div class="tiers" role="radiogroup" aria-label="Access tier">
    {#each tiers as t (t)}
      <label>
        <input type="radio" name="tier" value={t} bind:group={chosen} />
        <span><strong>{t}</strong>{t === current ? " (now)" : ""}<br /><span class="muted">{ABOUT[t] ?? ""}</span></span>
      </label>
    {/each}
  </div>
  <p class="muted">Azure charges a small fee for each file moved, and for leaving a tier before its minimum stay.</p>
  {#snippet actions()}
    <button class="secondary" onclick={onclose}>Cancel</button>
    <button disabled={!chosen || chosen === current} onclick={() => chosen && onconfirm(chosen)}>Move</button>
  {/snippet}
</Dialog>

<style>
  .tiers {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  label {
    display: flex;
    align-items: baseline;
    gap: 8px;
  }
</style>
