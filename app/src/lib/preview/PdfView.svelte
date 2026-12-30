<script lang="ts">
  // One page of a PDF at a time, drawn with pdf.js: the web views' own PDF
  // viewers differ between macOS and Windows. Loaded only when needed.
  import type { PDFDocumentProxy, RenderTask } from "pdfjs-dist";

  let { data }: { data: ArrayBuffer } = $props();

  let doc = $state.raw<PDFDocumentProxy | null>(null);
  let page = $state(1);
  let error = $state("");
  let width = $state(0);
  let canvas = $state<HTMLCanvasElement | null>(null);

  $effect(() => {
    const source = data;
    let closed = false;
    let close = () => {};
    doc = null;
    page = 1;
    error = "";
    void (async () => {
      try {
        const pdfjs = await import("pdfjs-dist/legacy/build/pdf.mjs");
        const worker = await import("pdfjs-dist/legacy/build/pdf.worker.min.mjs?url");
        if (closed) return;
        pdfjs.GlobalWorkerOptions.workerSrc = worker.default;
        // pdf.js takes the buffer over, so it gets its own copy.
        const task = pdfjs.getDocument({ data: new Uint8Array(source.slice(0)) });
        close = () => void task.destroy();
        const opened = await task.promise;
        if (!closed) doc = opened;
      } catch (e) {
        if (!closed) error = e instanceof Error && e.name === "PasswordException" ? "This PDF needs a password." : "This PDF can't be shown.";
      }
    })();
    return () => {
      closed = true;
      close();
    };
  });

  $effect(() => {
    if (!doc || !canvas || width < 20) return;
    const [d, c, n, w] = [doc, canvas, page, width];
    let stopped = false;
    let task: RenderTask | null = null;
    void (async () => {
      try {
        const p = await d.getPage(n);
        if (stopped) return;
        const scale = (w / p.getViewport({ scale: 1 }).width) * window.devicePixelRatio;
        const viewport = p.getViewport({ scale });
        c.width = Math.floor(viewport.width);
        c.height = Math.floor(viewport.height);
        task = p.render({ canvas: c, viewport });
        await task.promise;
      } catch {
        if (!stopped) error = "This page can't be shown.";
      }
    })();
    return () => {
      stopped = true;
      task?.cancel();
    };
  });
</script>

{#if error}
  <p class="muted">{error}</p>
{:else if !doc}
  <p class="muted">Loading…</p>
{/if}
<div class="page" bind:clientWidth={width} hidden={!!error}><canvas bind:this={canvas}></canvas></div>
{#if doc && !error && doc.numPages > 1}
  <div class="pages">
    <button class="secondary small" onclick={() => page--} disabled={page === 1} aria-label="Previous page">‹</button>
    <span class="muted">Page {page} of {doc.numPages}</span>
    <button class="secondary small" onclick={() => page++} disabled={page === doc.numPages} aria-label="Next page">›</button>
  </div>
{/if}

<style>
  canvas {
    display: block;
    width: 100%;
    background: #fff;
  }
  .pages {
    display: flex;
    justify-content: center;
    align-items: center;
    gap: 8px;
    margin-top: 8px;
  }
  .muted {
    color: var(--muted);
    font-size: 0.85rem;
  }
</style>
