<script lang="ts">
  // Read-only Properties ("Get Info") for one blob or virtual folder.
  import { onMount } from "svelte";
  import { api, toError, type BlobProperties, type FolderStats } from "$lib/api";
  import { formatSize } from "$lib/shared/format";
  import { isLocal } from "$lib/shared/local";

  type Target =
    | { kind: "file"; name: string }
    | { kind: "folder"; prefix: string; stats: FolderStats | "error" | undefined };

  let {
    accountId,
    container,
    target,
    onclose,
    onedit,
  }: {
    accountId: string;
    container: string;
    target: Target;
    onclose: () => void;
    /** Set when the details can be edited. */
    onedit?: () => void;
  } = $props();

  let info = $state<BlobProperties | null>(null);
  let error = $state("");
  let closeBtn: HTMLButtonElement | undefined = $state();

  const dateFmt = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "medium" });
  const fmtDate = (ms: number | null | undefined) => (ms != null ? dateFmt.format(new Date(ms)) : "");
  const yesNo = (b: boolean | null) => (b == null ? "" : b ? "Yes" : "No");

  function leaf(full: string): string {
    const trimmed = full.endsWith("/") ? full.slice(0, -1) : full;
    return trimmed.slice(trimmed.lastIndexOf("/") + 1);
  }

  const title = $derived(target.kind === "file" ? leaf(target.name) : leaf(target.prefix));

  /** Label/value pairs; empty values are hidden. */
  const rows = $derived.by((): [string, string][] => {
    if (target.kind === "folder") {
      const s = target.stats;
      const base: [string, string][] = [
        ["Kind", "Folder"],
        ["Path", `${container}/${target.prefix}`],
      ];
      if (s === undefined) return [...base, ["Contents", "Counting…"]];
      if (s === "error") return [...base, ["Contents", "Couldn't read this folder's size"]];
      const more = s.truncated ? "≥ " : "";
      return [
        ...base,
        ["Files", `${more}${s.files.toLocaleString()}`],
        ["Size", `${more}${formatSize(s.bytes)} (${s.bytes.toLocaleString()} bytes)`],
        ["Last change inside", fmtDate(s.lastModifiedMs)],
      ];
    }
    const p = info;
    if (!p) return [["Path", `${container}/${target.name}`]];
    const r: [string, string][] = [
      ["Path", `${container}/${p.name}`],
      [isLocal(accountId) ? "Location" : "URL", p.url],
      ["Size", p.size != null ? `${formatSize(p.size)} (${p.size.toLocaleString()} bytes)` : ""],
      ["Content type", p.contentType ?? ""],
      ["Created", fmtDate(p.createdMs)],
      ["Modified", fmtDate(p.lastModifiedMs)],
      ["Blob type", p.blobType ?? ""],
      [isLocal(accountId) ? "Availability" : "Access tier", p.accessTier ? `${p.accessTier}${p.accessTierInferred ? " (inferred)" : ""}` : ""],
      ["Leaving Archive", p.archiveStatus ? "Yes, Azure is still bringing it back" : ""],
      ["ETag", p.etag ?? ""],
      ["Content-MD5", p.contentMd5 ?? ""],
      ["Content encoding", p.contentEncoding ?? ""],
      ["Content language", p.contentLanguage ?? ""],
      ["Content disposition", p.contentDisposition ?? ""],
      ["Cache control", p.cacheControl ?? ""],
      ["Lease", [p.leaseState, p.leaseStatus].filter(Boolean).join(" / ")],
      ["Server encrypted", yesNo(p.serverEncrypted)],
      ["Version ID", p.versionId ?? ""],
    ];
    return r.filter(([, v]) => v !== "");
  });

  const metadata = $derived(info ? Object.entries(info.metadata) : []);

  onMount(() => {
    closeBtn?.focus();
    if (target.kind === "file") {
      api.getBlobProperties(accountId, container, target.name).then(
        (p) => (info = p),
        (e) => (error = toError(e).message),
      );
    }
  });
</script>

<div class="backdrop" role="presentation" onclick={(e) => e.target === e.currentTarget && onclose()}>
  <div class="dialog" role="dialog" aria-labelledby="props-title" tabindex="-1"
    onkeydown={(e) => e.key === "Escape" && onclose()}>
    <h2 id="props-title">{target.kind === "file" ? "📄" : "📁"} {title}</h2>
    <dl>
      {#each rows as [k, v] (k)}
        <dt>{k}</dt>
        <dd>{v}</dd>
      {/each}
    </dl>
    {#if target.kind === "file" && !info && !error}<p class="muted">Loading properties…</p>{/if}
    {#if metadata.length > 0}
      <h3>Metadata</h3>
      <dl>
        {#each metadata as [k, v] (k)}
          <dt>{k}</dt>
          <dd>{v}</dd>
        {/each}
      </dl>
    {/if}
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    <div class="actions">
      {#if onedit}<button class="secondary" onclick={onedit}>Edit Details…</button>{/if}
      <button bind:this={closeBtn} onclick={onclose}>Close</button>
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
    width: min(620px, calc(100vw - 32px));
    max-height: calc(100vh - 64px);
    overflow-y: auto;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 20px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    box-shadow: 0 12px 40px rgb(0 0 0 / 25%);
    outline: none;
  }
  h2 {
    margin: 0;
    font-size: 1.1rem;
    word-break: break-all;
  }
  h3 {
    margin: 6px 0 0;
    font-size: 0.9rem;
  }
  dl {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 4px 14px;
    margin: 0;
    font-size: 0.9rem;
  }
  dt {
    color: var(--muted);
  }
  dd {
    margin: 0;
    word-break: break-all;
    user-select: text;
  }
  .muted {
    margin: 0;
    color: var(--muted);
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
