<script lang="ts">
  // Shows the file selected in the active pane. Reads only what it needs, and
  // big files only when asked to.
  import { api, toError, type BlobEntry } from "$lib/api";
  import { formatDate, formatSize } from "$lib/shared/format";
  import { imageType } from "$lib/shared/images";
  import { isOnlineOnly } from "$lib/shared/local";
  import { leaf } from "$lib/shared/paths";
  import { decodeText, previewKind } from "./kind";
  import PdfView from "./PdfView.svelte";

  let {
    target,
    onclose,
  }: { target: { accountId: string; container: string; blob: BlobEntry } | null; onclose: () => void } = $props();

  const TEXT_BYTES = 256 * 1024;
  /** Images and PDFs up to this size load by themselves… */
  const AUTO_BYTES = 20 * 1024 * 1024;
  /** …up to this size when asked (the limit in `read_blob_start`)… */
  const MAX_BYTES = 100 * 1024 * 1024;
  /** …after this pause, so arrowing through a list loads nothing. */
  const DELAY_MS = 250;

  type Shown =
    | { kind: "image"; url: string }
    | { kind: "pdf"; data: ArrayBuffer }
    | { kind: "text"; text: string; cut: boolean }
    | { kind: "loading" }
    | { kind: "big" }
    | { kind: "online" }
    | { kind: "message"; text: string };

  let shown = $state.raw<Shown>({ kind: "loading" });
  /** The big file the user asked to see. */
  let allowed = $state<string | null>(null);

  // Same value while the same version of the same file is selected, so a
  // refresh of the listing doesn't load it again.
  const key = $derived(
    target && JSON.stringify([target.accountId, target.container, target.blob.name, target.blob.size, target.blob.lastModifiedMs]),
  );

  $effect(() => {
    if (key === null) return;
    const [accountId, container, name, size] = JSON.parse(key) as [string, string, string, number];
    const kind = previewKind({ name, contentType: target?.blob.contentType ?? null } as BlobEntry);
    if (kind === "none") {
      shown = { kind: "message", text: "No preview for this kind of file." };
      return;
    }
    if (target && isOnlineOnly(target.blob) && allowed !== key) {
      shown = { kind: "online" };
      return;
    }
    if (kind !== "text" && size > MAX_BYTES) {
      shown = { kind: "message", text: "Too big to preview. Open it instead." };
      return;
    }
    if (kind !== "text" && size > AUTO_BYTES && allowed !== key) {
      shown = { kind: "big" };
      return;
    }
    shown = { kind: "loading" };
    let gone = false;
    let url = "";
    const timer = setTimeout(async () => {
      try {
        const data = await api.readBlobStart(accountId, container, name, kind === "text" ? TEXT_BYTES : MAX_BYTES);
        if (gone) return;
        if (kind === "image") {
          url = URL.createObjectURL(new Blob([data], { type: imageType(name) }));
          shown = { kind, url };
        } else if (kind === "pdf") {
          shown = { kind, data };
        } else {
          const text = decodeText(data);
          shown = text === null ? { kind: "message", text: "No preview for this kind of file." } : { kind, text, cut: size > data.byteLength };
        }
      } catch (e) {
        if (!gone) shown = { kind: "message", text: `Couldn't load the preview: ${toError(e).message}` };
      }
    }, DELAY_MS);
    return () => {
      gone = true;
      clearTimeout(timer);
      if (url) URL.revokeObjectURL(url);
    };
  });
</script>

<aside aria-label="Preview">
  <header>
    <span class="name" title={target?.blob.name}>{target ? leaf(target.blob.name) : "Preview"}</span>
    <button class="close" title="Close preview" aria-label="Close preview" onclick={onclose}>×</button>
  </header>
  <div class="body">
    {#if !target}
      <p class="muted">Select one file to preview it.</p>
    {:else}
      <p class="muted">{formatSize(target.blob.size)} · {formatDate(target.blob.lastModifiedMs)}</p>
      {#if shown.kind === "image"}
        <!-- An SVG in an <img> can't run scripts. -->
        <img src={shown.url} alt={leaf(target.blob.name)}
          onerror={() => (shown = { kind: "message", text: "This image can't be shown." })} />
      {:else if shown.kind === "pdf"}
        <PdfView data={shown.data} />
      {:else if shown.kind === "text"}
        <pre>{shown.text}</pre>
        {#if shown.cut}<p class="muted">Showing the first {formatSize(TEXT_BYTES)}.</p>{/if}
      {:else if shown.kind === "big"}
        <p class="muted">This is a big file.</p>
        <button class="secondary small" onclick={() => (allowed = key)}>Load preview ({formatSize(target.blob.size)})</button>
      {:else if shown.kind === "online"}
        <p class="muted">This file is online only. Previewing it downloads it to this computer.</p>
        <button class="secondary small" onclick={() => (allowed = key)}>Load preview ({formatSize(target.blob.size)})</button>
      {:else if shown.kind === "loading"}
        <p class="muted">Loading…</p>
      {:else}
        <p class="muted">{shown.text}</p>
      {/if}
    {/if}
  </div>
</aside>

<style>
  aside {
    display: flex;
    flex-direction: column;
    width: clamp(220px, 28vw, 460px);
    min-height: 0;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--panel);
    overflow: hidden;
  }
  header {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 6px 8px 6px 12px;
    border-bottom: 1px solid var(--border);
  }
  .name {
    flex: 1;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .close {
    background: none;
    border: none;
    color: var(--muted);
    font-size: 1.1rem;
    padding: 0 6px;
  }
  .body {
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 4px 12px 12px;
  }
  img {
    max-width: 100%;
  }
  pre {
    margin: 0;
    font-family: ui-monospace, Menlo, Consolas, monospace;
    font-size: 0.8rem;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
    -webkit-user-select: text;
  }
  .muted {
    color: var(--muted);
    font-size: 0.85rem;
  }
</style>
