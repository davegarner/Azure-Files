<script lang="ts">
  // The picture on a tile: an icon, or for an image a small version of it
  // once the tile has been on screen for a moment.
  import type { BlobEntry } from "$lib/api";
  import { isImage } from "$lib/shared/images";
  import { hasThumbnail, thumbnail } from "./thumbnails";

  let { accountId, container, blob }: { accountId: string; container: string; blob: BlobEntry } = $props();

  /** So that scrolling past reads nothing. */
  const DELAY_MS = 200;

  let box = $state<HTMLElement | null>(null);
  let url = $state("");

  // Same value while it is the same version of the same file, so a refresh
  // of the listing doesn't start over.
  const key = $derived(
    hasThumbnail(blob) ? JSON.stringify([accountId, container, blob.name, blob.size, blob.lastModifiedMs]) : null,
  );

  $effect(() => {
    if (key === null || !box) return;
    const file = blobOf(key);
    let request: AbortController | null = null;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const stop = () => {
      clearTimeout(timer);
      request?.abort();
      request = null;
    };
    const load = async () => {
      const mine = (request = new AbortController());
      try {
        const picture = await thumbnail(file.accountId, file.container, file.blob, mine.signal);
        if (mine.signal.aborted) return;
        seen.disconnect();
        if (picture) url = URL.createObjectURL(picture);
      } catch {
        // The icon stays; tried again when it is next scrolled into view.
      }
    };
    const seen = new IntersectionObserver((entries) => {
      stop();
      if (entries.at(-1)?.isIntersecting) timer = setTimeout(load, DELAY_MS);
    });
    seen.observe(box);
    return () => {
      seen.disconnect();
      stop();
      if (url) URL.revokeObjectURL(url);
      url = "";
    };
  });

  /** What `key` stands for, without depending on the props themselves. */
  function blobOf(k: string) {
    const [accountId, container, name, size, lastModifiedMs] = JSON.parse(k);
    return { accountId, container, blob: { name, size, lastModifiedMs } as BlobEntry };
  }
</script>

<span class="box" bind:this={box}>
  {#if url}
    <!-- An SVG in an <img> can't run scripts. The name is on the tile. -->
    <img src={url} alt="" draggable="false" />
  {:else}
    <span aria-hidden="true">{blob.isDirectory ? "📁" : isImage(blob) ? "🖼️" : "📄"}</span>
  {/if}
</span>

<style>
  .box {
    display: grid;
    place-items: center;
    width: 100%;
    height: 100%;
    font-size: 2.6rem;
  }
  img {
    display: block;
    max-width: 100%;
    max-height: 100%;
    min-width: 0;
    min-height: 0;
    object-fit: contain;
    border-radius: 4px;
  }
</style>
