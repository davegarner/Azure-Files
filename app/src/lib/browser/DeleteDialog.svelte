<script lang="ts">
  // Confirmation for Delete / Delete permanently, worded from the account's
  // actual soft-delete policy.
  import type { DeletePolicy } from "$lib/api";

  let {
    mode,
    files,
    folders,
    policy,
    onconfirm,
    oncancel,
  }: {
    mode: "delete" | "purge";
    files: number;
    folders: number;
    policy: DeletePolicy | null;
    onconfirm: () => void;
    oncancel: () => void;
  } = $props();

  // Irreversible cases need an explicit acknowledgement.
  const irreversible = $derived(mode === "purge" || !policy?.known || !(policy.softDeleteEnabled || policy.recycleBin));
  let acknowledged = $state(false);

  const what = $derived(
    [files ? `${files} file${files === 1 ? "" : "s"}` : "", folders ? `${folders} folder${folders === 1 ? "" : "s"} (and everything in them)` : ""]
      .filter(Boolean)
      .join(" and "),
  );
</script>

<div class="backdrop" role="presentation">
  <div class="dialog" role="alertdialog" aria-labelledby="del-title" aria-describedby="del-desc">
    <h2 id="del-title">{mode === "purge" ? "Delete permanently?" : "Delete?"}</h2>
    <div id="del-desc">
      {#if mode === "purge"}
        <p>Permanently remove the soft-deleted versions and snapshots of {what}. <strong>This cannot be undone.</strong></p>
        <p class="muted">Azure keeps a soft-deleted blob itself until its retention period ends; only its versions and snapshots can be purged early.</p>
      {:else if !policy?.known}
        <p>Delete {what}?</p>
        <p class="warn">Couldn't read this account's soft-delete setting, so these items may not be recoverable.</p>
      {:else if policy.recycleBin}
        <p>Delete {what}?</p>
        <p class="ok">They go to the recycle bin, where you can restore them from OneDrive or SharePoint on the web.</p>
      {:else if policy.softDeleteEnabled}
        <p>Delete {what}?</p>
        <p class="ok">Soft delete is on: you can restore them for {policy.retentionDays ?? "?"} day{policy.retentionDays === 1 ? "" : "s"} using <em>Show deleted</em>.</p>
      {:else}
        <p>Delete {what}?</p>
        <p class="warn"><strong>Soft delete is off for this account. This deletion is permanent.</strong></p>
      {/if}
    </div>
    {#if irreversible}
      <label class="ack"><input type="checkbox" bind:checked={acknowledged} /> I understand this can't be undone</label>
    {/if}
    <div class="actions">
      <button class="secondary" onclick={oncancel}>Cancel</button>
      <button class="danger" onclick={onconfirm} disabled={irreversible && !acknowledged}>
        {mode === "purge" ? "Delete permanently" : "Delete"}
      </button>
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
    width: min(500px, calc(100vw - 32px));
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
  p {
    margin: 6px 0;
  }
  .muted {
    color: var(--muted);
    font-size: 0.9rem;
  }
  .warn {
    color: var(--danger);
  }
  .ok {
    color: #2e9d52;
  }
  .ack {
    display: flex;
    gap: 8px;
    align-items: center;
    margin-top: 12px;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 16px;
  }
</style>
