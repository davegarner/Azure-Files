<script lang="ts">
  // Folder-style browser for one container, with upload/download. Folders
  // are virtual: blob-name prefixes split on "/".
  import { onDestroy, onMount, untrack } from "svelte";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { Menu, type MenuItemOptions, type PredefinedMenuItemOptions } from "@tauri-apps/api/menu";
  import { open } from "@tauri-apps/plugin-dialog";
  import {
    api,
    formatSize,
    toError,
    type BlobEntry,
    type BulkActionKind,
    type CommandError,
    type DeletePolicy,
    type ConflictChoice,
    type FolderStats,
    type PasteMode,
    type TransferInfo,
    type TransferItem,
    type TransferKind,
  } from "./api";
  import ConflictDialog from "./ConflictDialog.svelte";
  import DeleteDialog from "./DeleteDialog.svelte";
  import PromptDialog from "./PromptDialog.svelte";
  import PropertiesDialog from "./PropertiesDialog.svelte";
  import { clipboard } from "./clipboard.svelte";
  import type { Command, Commands } from "./commands";
  import { folderStats as sharedFolderStats } from "./folderStats";
  import { isMac } from "./platform";
  import {
    contentChanged,
    drag,
    dropVerdict,
    endDrag,
    getPane,
    nextPane,
    onContentChanged,
    registerPane,
    type DragSource,
  } from "./workspace.svelte";

  let {
    accountId,
    container,
    paneKey,
    order = 0,
    active = true,
    initialPrefix = "",
    onback,
    onerror,
    onnavigate,
  }: {
    accountId: string;
    container: string;
    /** Identifies this pane for drops, F5/F6 and hit-testing. */
    paneKey: string;
    /** Position in the layout. */
    order?: number;
    /** Only the active pane handles keyboard shortcuts. */
    active?: boolean;
    /** Folder to show first (restored layout). */
    initialPrefix?: string;
    onback: () => void;
    onerror: (e: CommandError) => void;
    /** The folder shown changed. */
    onnavigate?: (prefix: string) => void;
  } = $props();

  let prefix = $state("");
  let folders = $state<string[]>([]);
  let blobs = $state<BlobEntry[]>([]);
  let nextMarker = $state<string | null>(null);
  let loading = $state(false);
  let error = $state("");
  let notice = $state("");
  // Guards against out-of-order responses when navigating quickly.
  let requestSeq = 0;

  // Per-folder totals, filled in after the listing; missing key = still counting.
  let folderStats = $state<Record<string, FolderStats | "error">>({});
  // Bumped on every fresh listing so stale stats requests are dropped.
  let statsGen = 0;
  const STATS_CONCURRENCY = 4;
  const filesBytes = $derived(blobs.reduce((sum, b) => (b.isDirectory || b.deleted ? sum : sum + b.size), 0));

  // Selection: full names (blobs) and full prefixes (folders).
  let selFiles = $state<Set<string>>(new Set());
  let selFolders = $state<Set<string>>(new Set());
  const selCount = $derived(selFiles.size + selFolders.size);
  const allSelected = $derived(
    folders.length + blobs.length > 0 && selFolders.size === folders.length && selFiles.size === blobs.length,
  );

  // Finder-style selection: click, Cmd/Ctrl-click to toggle, Shift-click or
  // Shift-arrow for a range from `anchor`; `cursor` is the row arrows move from.
  type Item = { kind: "folder"; key: string } | { kind: "file"; key: string; blob: BlobEntry };
  const items = $derived<Item[]>([
    ...folders.map((f): Item => ({ kind: "folder", key: f })),
    ...blobs.map((b): Item => ({ kind: "file", key: b.name, blob: b })),
  ]);
  let anchor = $state<string | null>(null);
  let cursor = $state<string | null>(null);
  /** Live blobs can't be selected in the "Show deleted" view. */
  const selectable = (it: Item) => !(showDeleted && it.kind === "file" && !it.blob.deleted);
  const isSel = (it: Item) => (it.kind === "folder" ? selFolders.has(it.key) : selFiles.has(it.key));
  const selectedBlobs = $derived(blobs.filter((b) => selFiles.has(b.name) && !b.deleted));

  let planning = $state(false);
  let dragging = $state(false);

  // Soft-delete support.
  let showDeleted = $state(false);
  let policy = $state<DeletePolicy | null>(null);
  let confirmMode = $state<"delete" | "purge" | null>(null);
  let working = $state(false);
  const selDeletedFiles = $derived(blobs.filter((b) => b.deleted && selFiles.has(b.name)).length);
  const purgeBlockedReason = $derived(
    !policy?.known
      ? "Couldn't read this account's soft-delete setting."
      : !policy.allowPermanentDelete
        ? "This account doesn't allow permanent delete; Azure removes soft-deleted blobs when retention ends."
        : "",
  );
  type ConflictKind = TransferKind | "rename" | "paste";
  let conflict = $state<{
    name: string;
    kind: ConflictKind;
    remaining: number;
    resolve: (r: { choice: ConflictChoice; applyAll: boolean }) => void;
  } | null>(null);

  const crumbs = $derived(
    prefix
      .split("/")
      .filter((s) => s !== "")
      .map((name, i, all) => ({ name, prefix: all.slice(0, i + 1).join("/") + "/" })),
  );
  const parentPrefix = $derived(crumbs.length > 1 ? crumbs[crumbs.length - 2].prefix : "");

  function leaf(full: string): string {
    const trimmed = full.endsWith("/") ? full.slice(0, -1) : full;
    return trimmed.slice(trimmed.lastIndexOf("/") + 1);
  }

  const dateFmt = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });

  async function load(newPrefix: string, append: boolean) {
    const seq = ++requestSeq;
    loading = true;
    error = "";
    try {
      const page = await api.listFolder(accountId, container, newPrefix, append ? nextMarker : null, showDeleted);
      if (seq !== requestSeq) return;
      if (!append || newPrefix !== prefix) {
        selFiles = new Set();
        selFolders = new Set();
        anchor = null;
        cursor = null;
      }
      if (prefix !== newPrefix) onnavigate?.(newPrefix);
      prefix = newPrefix;
      folders = append ? [...folders, ...page.folders] : page.folders;
      blobs = append ? [...blobs, ...page.blobs] : page.blobs;
      nextMarker = page.nextMarker;
      if (!append) {
        statsGen++;
        folderStats = {};
      }
      fetchStats(page.folders, statsGen);
    } catch (e) {
      if (seq !== requestSeq) return;
      failWith(e);
    } finally {
      if (seq === requestSeq) loading = false;
    }
  }

  /** Count files/bytes for each folder, a few at a time; results from an older listing are dropped. */
  async function fetchStats(list: string[], gen: number) {
    const queue = [...list];
    const acct = accountId;
    const cont = container;
    const worker = async () => {
      for (let f = queue.shift(); f !== undefined; f = queue.shift()) {
        if (gen !== statsGen) return;
        let r: FolderStats | "error";
        try {
          r = await sharedFolderStats(acct, cont, f);
        } catch {
          r = "error";
        }
        if (gen !== statsGen) return;
        folderStats[f] = r;
      }
    };
    await Promise.all(Array.from({ length: Math.min(STATS_CONCURRENCY, queue.length) }, worker));
  }

  function plural(n: number, word: string): string {
    return `${n.toLocaleString()} ${word}${n === 1 ? "" : "s"}`;
  }

  export function refresh() {
    load(prefix, false);
  }

  // Refresh (debounced) when an upload lands in the folder being viewed.
  let refreshTimer: ReturnType<typeof setTimeout> | null = null;
  export function transferCompleted(t: TransferInfo) {
    if (t.kind !== "upload" || t.accountId !== accountId || t.container !== container) return;
    const rest = t.blobName.startsWith(prefix) ? t.blobName.slice(prefix.length) : null;
    if (rest === null) return;
    if (refreshTimer) clearTimeout(refreshTimer);
    refreshTimer = setTimeout(refresh, 600);
  }

  // Reload from the root whenever the account or container changes (the
  // first load opens the restored folder).
  let firstLoad = true;
  // Props may be getters over a bigger object (the pane's state, which also
  // holds the folder); deriveds only change when the value does, so
  // navigating doesn't re-run these effects.
  const accountKey = $derived(accountId);
  const containerKey = $derived(container);
  $effect(() => {
    accountKey;
    containerKey;
    // Only account/container are dependencies; load() reads other state.
    untrack(() => {
      showDeleted = false;
      load(firstLoad ? initialPrefix : "", false);
      firstLoad = false;
    });
  });

  /** Another pane (or this one) changed this container: refresh soon. */
  function scheduleRefresh() {
    if (refreshTimer) clearTimeout(refreshTimer);
    refreshTimer = setTimeout(refresh, 150);
  }

  /** Report a change so every pane showing the container refreshes. */
  function changed(...containers: string[]) {
    for (const c of new Set(containers)) contentChanged(accountId, c);
  }

  // Delete policy is per account.
  $effect(() => {
    const id = accountKey;
    policy = null;
    api.getDeletePolicy(id).then(
      (p) => {
        if (id === accountId) policy = p;
      },
      () => {},
    );
  });

  // ---------- rename / new folder ----------

  let prompt = $state<"rename" | "newFolder" | null>(null);
  /** The single selected item (folder prefix or blob name), if exactly one. */
  const renameTarget = $derived(selCount === 1 ? ([...selFolders][0] ?? [...selFiles][0] ?? null) : null);

  async function doRename(newName: string): Promise<string | void> {
    const from = renameTarget;
    if (!from) return "Select one item to rename.";
    let plan;
    try {
      plan = await api.planRename(accountId, container, from, newName);
    } catch (e) {
      return promptError(e);
    }
    prompt = null;
    const items = await resolveConflicts(plan, "rename", (t) => t.to);
    if (items === null) return;
    if (items.length === 0) {
      notice = "Nothing renamed.";
      return;
    }
    working = true;
    error = "";
    notice = "";
    try {
      const r = await api.runRenames(accountId, container, items);
      const skipped = plan.length - items.length;
      notice = `Renamed ${r.succeeded} item${r.succeeded === 1 ? "" : "s"}${skipped ? `, ${skipped} skipped` : ""}${r.failed.length ? `, ${r.failed.length} failed` : ""}.`;
      if (r.failed.length) error = failureLines(r.failed);
      changed(container);
    } catch (e) {
      failWith(e);
    } finally {
      working = false;
    }
  }

  /**
   * Error for the name prompt to show. An expired sign-in closes the prompt
   * and goes to the pane instead, which offers Sign in.
   */
  function promptError(e: unknown): string | void {
    const err = toError(e);
    if (err.code !== "sign_in_required") return err.message;
    prompt = null;
    onerror(err);
  }

  async function doNewFolder(name: string): Promise<string | void> {
    try {
      const created = await api.createFolder(accountId, container, prefix, name);
      prompt = null;
      changed(container);
      await load(created, false);
    } catch (e) {
      return promptError(e);
    }
  }

  function toggleDeleted() {
    showDeleted = !showDeleted;
    load(prefix, false);
  }

  // ---------- delete / restore / purge ----------

  async function runBulk(action: BulkActionKind) {
    confirmMode = null;
    working = true;
    error = "";
    notice = "";
    const deletedNames = new Set(blobs.filter((b) => b.deleted).map((b) => b.name));
    const files = [...selFiles].filter((n) => action === "delete" || deletedNames.has(n));
    const dirs = [...selFolders];
    try {
      const r = await api.bulkAction(accountId, container, action, files, dirs);
      const verb = action === "delete" ? "Deleted" : action === "restore" ? "Restored" : "Processed";
      const parts = [`${verb} ${r.succeeded} item${r.succeeded === 1 ? "" : "s"}`];
      if (action === "purge") {
        parts.push(`${r.purged} version/snapshot${r.purged === 1 ? "" : "s"} purged`);
        if (r.notPurgeable.length) parts.push(`${r.notPurgeable.length} kept by Azure until retention ends`);
      }
      if (r.failed.length) {
        parts.push(`${r.failed.length} failed`);
        error = failureLines(r.failed);
      }
      notice = parts.join(", ") + ".";
      changed(container);
    } catch (e) {
      failWith(e);
    } finally {
      working = false;
    }
  }

  function toggle(set: Set<string>, key: string): Set<string> {
    const s = new Set(set);
    if (s.has(key)) s.delete(key);
    else s.add(key);
    return s;
  }

  function toggleAll() {
    if (allSelected) {
      selFiles = new Set();
      selFolders = new Set();
    } else {
      selFiles = new Set(blobs.map((b) => b.name));
      selFolders = new Set(folders);
    }
  }

  // ---------- conflicts ----------

  /** Ask about each existing destination; null = user cancelled everything. */
  async function resolveConflicts<T extends { exists: boolean }>(
    items: T[],
    kind: ConflictKind,
    nameOf: (t: T) => string,
  ): Promise<T[] | null> {
    const total = items.filter((i) => i.exists).length;
    let seen = 0;
    let applyAll: ConflictChoice | null = null;
    const out: T[] = [];
    for (const it of items) {
      if (!it.exists) {
        out.push(it);
        continue;
      }
      let choice = applyAll;
      if (!choice) {
        const r = await new Promise<{ choice: ConflictChoice; applyAll: boolean }>((resolve) => {
          conflict = {
            name: nameOf(it),
            kind,
            remaining: total - seen - 1,
            resolve,
          };
        });
        conflict = null;
        if (r.choice === "cancel") return null;
        choice = r.choice;
        if (r.applyAll) applyAll = r.choice;
      }
      seen++;
      if (choice === "overwrite") out.push(it);
    }
    return out;
  }

  async function run(kind: TransferKind, plan: () => Promise<TransferItem[]>) {
    planning = true;
    error = "";
    notice = "";
    try {
      const planned = await plan();
      if (planned.length === 0) {
        notice = kind === "upload" ? "Nothing to upload (empty folder?)." : "Nothing to download.";
        return;
      }
      const items = await resolveConflicts(planned, kind, (t) => (kind === "upload" ? t.blobName : t.localPath));
      if (items === null) return;
      const skipped = planned.length - items.length;
      if (items.length > 0) await api.startTransfers(kind, accountId, container, items);
      notice = `${items.length} file${items.length === 1 ? "" : "s"} queued for ${kind}${skipped ? `, ${skipped} skipped` : ""}.`;
    } catch (e) {
      failWith(e);
    } finally {
      planning = false;
    }
  }

  // ---------- upload ----------

  function uploadPaths(paths: string[], target = prefix) {
    if (paths.length === 0) return;
    run("upload", () => api.planUpload(accountId, container, target, paths));
  }

  async function pickFiles() {
    const r = await open({ multiple: true, directory: false, title: "Upload files" });
    if (r) uploadPaths(Array.isArray(r) ? r : [r]);
  }

  async function pickFolder() {
    const r = await open({ multiple: false, directory: true, title: "Upload folder" });
    if (r) uploadPaths(Array.isArray(r) ? r : [r]);
  }

  // ---------- download ----------

  async function downloadSelected() {
    const dest = await open({ multiple: false, directory: true, title: "Download to folder" });
    if (!dest || Array.isArray(dest)) return;
    const files = blobs.filter((b) => selFiles.has(b.name)).map((b) => ({ name: b.name, size: b.size }));
    const dirs = [...selFolders];
    const current = prefix;
    run("download", () => api.planDownload(accountId, container, current, files, dirs, dest));
  }

  // ---------- click selection ----------

  function setSelection(list: Item[]) {
    selFolders = new Set(list.filter((i) => i.kind === "folder").map((i) => i.key));
    selFiles = new Set(list.filter((i) => i.kind === "file").map((i) => i.key));
  }

  function selectOnly(it: Item) {
    setSelection([it]);
    anchor = cursor = it.key;
  }

  function toggleItem(it: Item) {
    if (it.kind === "folder") selFolders = toggle(selFolders, it.key);
    else selFiles = toggle(selFiles, it.key);
    anchor = cursor = it.key;
  }

  /** Select everything between `anchor` and `it` (inclusive). */
  function rangeTo(it: Item) {
    const to = items.findIndex((i) => i.key === it.key);
    let from = items.findIndex((i) => i.key === anchor);
    if (from < 0) from = to;
    const [a, b] = from <= to ? [from, to] : [to, from];
    setSelection(items.slice(a, b + 1).filter(selectable));
    cursor = it.key;
    if (anchor === null) anchor = it.key;
  }

  function rowClick(e: MouseEvent, it: Item) {
    if (suppressClick) return;
    if ((e.target as HTMLElement).closest("input, button")) return; // checkbox / link
    if (!selectable(it)) return;
    if (e.shiftKey) rangeTo(it);
    else if (isMac ? e.metaKey : e.ctrlKey) toggleItem(it);
    else selectOnly(it);
  }

  function rowDblClick(e: MouseEvent, it: Item) {
    if ((e.target as HTMLElement).closest("input, button")) return;
    if (it.kind === "folder") load(it.key, false);
    else if (!it.blob.deleted) openFiles([it.blob]);
  }

  function moveCursor(delta: number, extend: boolean) {
    const list = items.filter(selectable);
    if (list.length === 0) return;
    const idx = list.findIndex((i) => i.key === cursor);
    const next = idx < 0 ? (delta > 0 ? 0 : list.length - 1) : Math.max(0, Math.min(list.length - 1, idx + delta));
    if (extend) rangeTo(list[next]);
    else selectOnly(list[next]);
    // This pane's table only: another pane may show the same folder.
    tableEl?.querySelector(`tr[data-key="${CSS.escape(list[next].key)}"]`)?.scrollIntoView({ block: "nearest" });
  }

  let tableEl = $state<HTMLTableElement | null>(null);

  function selectAll() {
    setSelection(items.filter(selectable));
  }

  function clearSelection() {
    setSelection([]);
    anchor = cursor = null;
  }

  // ---------- open ----------

  /** Open is a single folder (navigate) or one or more live files. */
  const canOpen = $derived(
    !showDeleted &&
      ((selFolders.size === 1 && selFiles.size === 0) ||
        (selFolders.size === 0 && selectedBlobs.length > 0 && selectedBlobs.length === selFiles.size)),
  );

  function openSelection() {
    if (!canOpen) return;
    if (selFolders.size === 1) load([...selFolders][0], false);
    else openFiles(selectedBlobs);
  }

  /** Download each blob to the cache (unless current) and open it. */
  async function openFiles(list: BlobEntry[], withApp: string | null = null) {
    error = "";
    notice = "";
    let downloading = 0;
    const keptLocal: string[] = [];
    const failures: string[] = [];
    for (const b of list) {
      try {
        const r = await api.openBlob(accountId, container, b, withApp);
        if (r.downloading) downloading++;
        if (r.localChanges) keptLocal.push(leaf(b.name));
      } catch (e) {
        const err = toError(e);
        if (err.code === "sign_in_required") return onerror(err);
        failures.push(`${leaf(b.name)}: ${err.message}`);
      }
    }
    if (failures.length) error = failures.slice(0, 5).join("\n");
    const ok = list.length - failures.length;
    if (downloading > 0) {
      notice = `Downloading ${plural(downloading, "file")}; ${downloading === 1 ? "it opens" : "they open"} when the download finishes.`;
    } else if (ok > 0) {
      notice = ok === 1 ? `Opened ${leaf(list[0].name)}.` : `Opened ${plural(ok, "file")}.`;
    }
    if (keptLocal.length) {
      notice += ` Opened your edited copy of ${keptLocal.join(", ")}: it has changes not uploaded, and Azure has a newer version.`;
    }
  }

  /** macOS Quick Look (Space) for one selected file. */
  async function quickLook() {
    const b = selectedBlobs[0];
    if (!isMac || showDeleted || !b || selCount !== 1) return;
    error = "";
    try {
      const r = await api.quickLookBlob(accountId, container, b);
      notice = r.downloading ? `Downloading ${leaf(b.name)} for Quick Look…` : "";
    } catch (e) {
      failWith(e);
    }
  }

  // ---------- drag out to Finder / Explorer ----------

  /** A drag from this window is in progress: its drop isn't an upload. */
  let draggingOut = false;

  // Pointer-driven drags: plain drag moves/copies inside the app (onto a
  // pane, folder row or breadcrumb); Option/Alt-drag hands real files to
  // Finder/Explorer. (HTML5 drag-and-drop can't be used: Tauri's own file
  // drop handling disables it inside the window on Windows.)
  const DRAG_THRESHOLD = 5;
  let press: { x: number; y: number; it: Item } | null = null;
  /** The click that ends a drag must not change the selection. */
  let suppressClick = false;

  function rowPointerDown(e: PointerEvent, it: Item) {
    if (e.button !== 0 || (e.target as HTMLElement).closest("input, button")) return;
    if (showDeleted || !selectable(it) || (it.kind === "file" && it.blob.deleted)) return;
    press = { x: e.clientX, y: e.clientY, it };
  }

  function onPointerMove(e: PointerEvent) {
    if (drag.src?.paneKey === paneKey) {
      trackDrag(e);
      return;
    }
    if (!press || drag.src) return;
    if (Math.hypot(e.clientX - press.x, e.clientY - press.y) < DRAG_THRESHOLD) return;
    const it = press.it;
    press = null;
    if (!isSel(it)) selectOnly(it);
    suppressClick = true;
    if (e.altKey) {
      startDragOut();
      return;
    }
    drag.src = {
      paneKey,
      accountId,
      container,
      blobs: selectedBlobs.map((b) => b.name),
      folders: [...selFolders],
    } satisfies DragSource;
    trackDrag(e);
  }

  /** Work out the drop target under the cursor and what a drop would do. */
  function trackDrag(e: PointerEvent | KeyboardEvent) {
    const src = drag.src;
    if (!src) return;
    if ("clientX" in e) {
      drag.x = e.clientX;
      drag.y = e.clientY;
    }
    const el = document.elementFromPoint(drag.x, drag.y) as HTMLElement | null;
    const paneEl = el?.closest<HTMLElement>("[data-pane]");
    const pane = paneEl?.dataset.pane ? getPane(paneEl.dataset.pane) : undefined;
    const loc = pane?.location() ?? null;
    const prefixAttr = el?.closest<HTMLElement>("[data-drop-prefix]")?.dataset.dropPrefix;
    const destPrefix = prefixAttr ?? loc?.prefix ?? "";
    const mods = { altKey: e.altKey, metaKey: e.metaKey, shiftKey: e.shiftKey };
    const v = dropVerdict(src, loc, destPrefix, mods);
    drag.mode = v.mode;
    drag.reason = pane
      ? v.reason
      : paneEl
        ? "Open a container in this pane to drop here."
        : "Drop on a pane, folder or breadcrumb.";
    const next = pane && !drag.reason ? { paneKey: pane.key, prefix: destPrefix } : null;
    // Reassign only when the target changes: every row reads it on each move.
    if (next?.paneKey !== drag.target?.paneKey || next?.prefix !== drag.target?.prefix) drag.target = next;
  }

  /** Folder in this pane an in-app drag would drop into (rows compare against it). */
  const dropOverPrefix = $derived(drag.target?.paneKey === paneKey ? drag.target.prefix : null);
  const isDropOver = (p: string) => dropOverPrefix === p;

  function onPointerUp() {
    press = null;
    if (drag.src?.paneKey !== paneKey) return;
    const src = drag.src;
    const target = drag.target;
    const mode = drag.mode;
    endDrag();
    setTimeout(() => (suppressClick = false), 0);
    if (target) getPane(target.paneKey)?.drop(src, target.prefix, mode);
  }

  async function startDragOut() {
    const files = selectedBlobs;
    if (files.length === 0) {
      notice = "Only files can be dragged out; use Download for folders.";
      return;
    }
    error = "";
    notice = selFolders.size > 0 ? "Folders can't be dragged out yet; use Download for them." : "";
    draggingOut = true;
    try {
      const r = await api.dragOut(accountId, container, files);
      if (!r.started) {
        draggingOut = false;
        notice = `Getting ${plural(r.downloading, "file")} ready; drag again when the download finishes.`;
      }
    } catch (err) {
      draggingOut = false;
      failWith(err);
    }
  }

  async function openWith() {
    const b = selectedBlobs[0];
    if (!b || selectedBlobs.length !== 1) return;
    const app = await open({
      title: `Open ${leaf(b.name)} with`,
      multiple: false,
      directory: false,
      defaultPath: isMac ? "/Applications" : undefined,
      filters: isMac ? undefined : [{ name: "Programs", extensions: ["exe"] }],
    });
    if (!app || Array.isArray(app)) return;
    openFiles([b], app);
  }

  // ---------- copy / cut / paste / duplicate ----------

  const clip = $derived(clipboard.clip);
  const clipCount = $derived(clip ? clip.blobs.length + clip.folders.length : 0);
  /** Live items only: soft-deleted blobs can't be copied. */
  const canClip = $derived(!showDeleted && selCount > 0 && selFiles.size === selectedBlobs.length);
  const pasteBlockedReason = $derived(
    !clip ? "Nothing to paste." : clip.accountId !== accountId ? "Paste between storage accounts isn't supported yet." : "",
  );
  /** Cut rows in this view are shown dimmed until pasted. */
  const cutKeys = $derived(
    new Set(
      clip?.mode === "move" && clip.accountId === accountId && clip.container === container
        ? [...clip.blobs, ...clip.folders]
        : [],
    ),
  );

  function copySelection(mode: PasteMode) {
    if (!canClip) return;
    clipboard.clip = { mode, accountId, container, blobs: selectedBlobs.map((b) => b.name), folders: [...selFolders] };
    error = "";
    notice =
      mode === "move"
        ? `Cut ${plural(selCount, "item")}; paste in another folder to move ${selCount === 1 ? "it" : "them"}.`
        : `Copied ${plural(selCount, "item")}.`;
  }

  /** First few failures of a bulk action, one per line. */
  function failureLines(failed: { name: string; error: string }[]): string {
    return failed
      .slice(0, 5)
      .map((f) => `${f.name}: ${f.error}`)
      .join("\n");
  }

  /** Sign-in errors go to the pane (it offers Sign in); others show here. */
  function failWith(e: unknown) {
    const err = toError(e);
    if (err.code === "sign_in_required") onerror(err);
    else error = err.message;
  }

  /** Plan, confirm conflicts, then copy or move items into `destPrefix`. */
  async function pasteItems(
    srcContainer: string,
    srcBlobs: string[],
    srcFolders: string[],
    mode: PasteMode,
    destPrefix = prefix,
  ) {
    error = "";
    notice = "";
    planning = true;
    let plan;
    try {
      plan = await api.planPaste(accountId, srcContainer, srcBlobs, srcFolders, container, destPrefix, mode);
    } catch (e) {
      failWith(e);
      return false;
    } finally {
      planning = false;
    }
    const items = await resolveConflicts(plan, "paste", (t) => t.to);
    if (items === null) return false;
    if (items.length === 0) {
      notice = "Nothing pasted.";
      return false;
    }
    working = true;
    try {
      const r = await api.runPaste(accountId, srcContainer, container, items, srcFolders, mode);
      const skipped = plan.length - items.length;
      notice = `${mode === "move" ? "Moved" : "Copied"} ${plural(r.succeeded, "item")}${skipped ? `, ${skipped} skipped` : ""}${r.failed.length ? `, ${r.failed.length} failed` : ""}.`;
      if (r.failed.length) error = failureLines(r.failed);
      changed(container, srcContainer);
      return r.failed.length === 0;
    } catch (e) {
      failWith(e);
      return false;
    } finally {
      working = false;
    }
  }

  /** `asMove`: macOS Cmd+Option+V moves items that were copied. */
  async function paste(asMove = false) {
    const c = clipboard.clip;
    if (!c || showDeleted || busy) return;
    if (pasteBlockedReason) {
      error = pasteBlockedReason;
      return;
    }
    const mode: PasteMode = asMove ? "move" : c.mode;
    const ok = await pasteItems(c.container, c.blobs, c.folders, mode);
    // As in Finder/Explorer, moved items can't be pasted again.
    if (ok && mode === "move" && clipboard.clip === c) clipboard.clip = null;
  }

  function duplicate() {
    if (!canClip || busy) return;
    pasteItems(container, selectedBlobs.map((b) => b.name), [...selFolders], "copy");
  }

  // ---------- properties ----------

  /** Key of the item whose Properties are shown (prefix for folders). */
  let propsKey = $state<string | null>(null);
  const propsTarget = $derived(
    propsKey === null
      ? null
      : propsKey.endsWith("/")
        ? { kind: "folder" as const, prefix: propsKey, stats: folderStats[propsKey] }
        : { kind: "file" as const, name: propsKey },
  );
  /** Soft-deleted blobs have no readable properties, so only in the live view. */
  const canShowProperties = $derived(!showDeleted && renameTarget !== null);

  function showProperties() {
    if (canShowProperties) propsKey = renameTarget;
  }

  // ---------- context menu ----------

  type MenuEntry = MenuItemOptions | PredefinedMenuItemOptions;
  const SEP: PredefinedMenuItemOptions = { item: "Separator" };
  // Shortcut hints shown in the menu; the keys themselves are handled in onKeydown.
  const keys = isMac
    ? { open: "Cmd+O", rename: "Enter", props: "Cmd+I", del: "Cmd+Backspace" }
    : { open: "Enter", rename: "F2", props: "Alt+Enter", del: "Delete" };
  let lastMenu: Menu | null = null;

  async function popup(entries: MenuEntry[]) {
    const old = lastMenu;
    lastMenu = await Menu.new({ items: entries });
    old?.close().catch(() => {});
    await lastMenu.popup();
  }

  const busy = $derived(planning || working);
  const n = (count: number) => (count > 1 ? ` (${count})` : "");

  /** Menu item for a command: enabled and run exactly as the button bar does. */
  function entry(cmd: Command | undefined, text: string, accelerator?: string): MenuEntry {
    return { text, enabled: !!cmd?.enabled, accelerator, action: () => cmd?.run() };
  }

  function selectionMenu(): MenuEntry[] {
    const c = commands();
    if (showDeleted) {
      return [entry(c.restore, c.restore?.label ?? "Restore"), entry(c.purge, "Delete Permanently…")];
    }
    const single = selectedBlobs.length === 1 && selCount === 1;
    return [
      entry(c.open, "Open", keys.open),
      { text: "Open With…", enabled: single, action: openWith },
      ...(c.view ? [entry(c.view, "Quick Look", "Space")] : []),
      SEP,
      entry(c.download, `${c.download?.label}…`),
      entry(c.rename, "Rename…", keys.rename),
      SEP,
      entry(c.cut, "Cut", "CmdOrCtrl+X"),
      entry(c.copy, "Copy", "CmdOrCtrl+C"),
      entry(c.paste, c.paste?.label ?? "Paste", "CmdOrCtrl+V"),
      entry(c.duplicate, "Duplicate", isMac ? "Cmd+D" : undefined),
      SEP,
      entry(c.properties, "Properties", keys.props),
      SEP,
      entry(c.delete, `${c.delete?.label}…`, keys.del),
    ];
  }

  function backgroundMenu(): MenuEntry[] {
    // Always enabled here (the bar's Refresh waits for a load to finish).
    const refreshItem: MenuEntry = { text: "Refresh", action: refresh };
    if (showDeleted) return [refreshItem];
    const c = commands();
    return [
      entry(c.newFolder, "New Folder…"),
      SEP,
      entry(c.upload, "Upload Files…"),
      entry(c.uploadFolder, "Upload Folder…"),
      SEP,
      entry(c.paste, c.paste?.label ?? "Paste", "CmdOrCtrl+V"),
      SEP,
      refreshItem,
      { text: "Select All", enabled: items.length > 0, accelerator: "CmdOrCtrl+A", action: selectAll },
    ];
  }

  // ---------- button bar ----------

  /** What the top button bar can do in this pane now (same rules as the menus). */
  export function commands(): Commands {
    const up: Command = {
      enabled: true,
      run: () => (prefix ? load(parentPrefix, false) : onback()),
      reason: "",
    };
    const refreshCmd: Command = { enabled: !loading, run: refresh };
    const nothing = selCount === 0 ? "Select files or folders first" : "";
    if (showDeleted) {
      const restorable = selDeletedFiles + selFolders.size;
      return {
        up,
        refresh: refreshCmd,
        restore: {
          enabled: !working && restorable > 0,
          run: () => runBulk("restore"),
          label: `Restore${n(restorable)}`,
          reason: restorable > 0 ? "" : "Select deleted items first",
        },
        purge: {
          enabled: !working && !purgeBlockedReason && restorable > 0,
          run: () => (confirmMode = "purge"),
          reason: purgeBlockedReason || (restorable > 0 ? "" : "Select deleted items first"),
        },
      };
    }
    const single = selectedBlobs.length === 1 && selCount === 1;
    const oneFile = single ? "" : "Select one file";
    const toPane = (mode: PasteMode): Command => ({
      enabled: canClip && !busy,
      run: () => sendToNextPane(mode),
      reason: nothing,
    });
    return {
      up,
      refresh: refreshCmd,
      newFolder: { enabled: !busy, run: () => (prompt = "newFolder") },
      upload: { enabled: !busy, run: pickFiles },
      uploadFolder: { enabled: !busy, run: pickFolder },
      download: { enabled: !busy && selCount > 0, run: downloadSelected, label: `Download${n(selCount)}`, reason: nothing },
      cut: { enabled: canClip, run: () => copySelection("move"), reason: nothing },
      copy: { enabled: canClip, run: () => copySelection("copy"), reason: nothing },
      paste: {
        enabled: !busy && clip !== null && pasteBlockedReason === "",
        run: () => paste(),
        label: `${clip?.mode === "move" ? "Move Here" : "Paste"}${n(clipCount)}`,
        reason: pasteBlockedReason,
      },
      duplicate: { enabled: canClip && !busy, run: duplicate, reason: nothing },
      ...(isMac ? { view: { enabled: single, run: quickLook, reason: oneFile } } : {}),
      open: { enabled: canOpen, run: openSelection, reason: nothing },
      rename: {
        enabled: !busy && renameTarget !== null,
        run: () => (prompt = "rename"),
        reason: renameTarget ? "" : "Select one file or folder",
      },
      properties: { enabled: canShowProperties, run: showProperties, reason: renameTarget ? "" : "Select one file or folder" },
      delete: {
        enabled: !working && selCount > 0,
        run: () => (confirmMode = "delete"),
        label: `Delete${n(selCount)}`,
        reason: nothing,
      },
      copyToPane: toPane("copy"),
      moveToPane: toPane("move"),
    };
  }

  function rowContextMenu(e: MouseEvent, it: Item) {
    e.preventDefault();
    e.stopPropagation();
    if (!selectable(it)) return;
    // Like Finder/Explorer: right-clicking outside the selection selects that row.
    if (!isSel(it)) selectOnly(it);
    popup(selectionMenu());
  }

  function backgroundContextMenu(e: MouseEvent) {
    e.preventDefault();
    clearSelection();
    popup(backgroundMenu());
  }

  // ---------- keyboard ----------

  /** F5 / F6: copy or move the selection to the next pane's folder. */
  function sendToNextPane(mode: PasteMode) {
    if (!canClip) return;
    const target = nextPane(paneKey);
    const loc = target?.location();
    if (!target || !loc) {
      error = "Open a container in another pane first.";
      return;
    }
    const src: DragSource = { paneKey, accountId, container, blobs: selectedBlobs.map((b) => b.name), folders: [...selFolders] };
    const v = dropVerdict(src, loc, loc.prefix, { altKey: mode === "copy", metaKey: mode === "move", shiftKey: false });
    if (v.reason) {
      error = v.reason;
      return;
    }
    target.drop(src, loc.prefix, mode);
  }

  function runIfEnabled(cmd: Command | undefined) {
    if (cmd?.enabled) cmd.run();
  }

  function onKeydown(e: KeyboardEvent) {
    // Escape cancels a drag; modifier changes update what it would do.
    if (drag.src?.paneKey === paneKey) {
      if (e.key === "Escape") endDrag();
      else trackDrag(e);
      e.preventDefault();
      return;
    }
    if (!active) return;
    // Leave keys alone while a dialog is open or a text field has focus.
    if (document.querySelector(".backdrop")) return;
    const t = e.target as HTMLElement;
    if (t.isContentEditable || (t.tagName === "INPUT" && (t as HTMLInputElement).type !== "checkbox") || t.tagName === "TEXTAREA" || t.tagName === "SELECT") return;

    const mod = isMac ? e.metaKey : e.ctrlKey;
    const k = e.key;
    let handled = true;
    // e.code for letters: Option changes e.key on macOS (Option+V is "√").
    if (k === "F5" && !mod) sendToNextPane("copy");
    else if (k === "F6" && !mod) sendToNextPane("move");
    else if (mod && e.code === "KeyC" && !e.altKey) copySelection("copy");
    else if (mod && e.code === "KeyX" && !e.altKey) copySelection("move");
    else if (mod && e.code === "KeyV") paste(isMac && e.altKey);
    else if (isMac && mod && e.code === "KeyD") duplicate();
    else if (isMac && k === " " && !mod && !e.altKey && t.tagName !== "INPUT") quickLook();
    else if (mod && k.toLowerCase() === "a") selectAll();
    else if (k === "Escape") clearSelection();
    else if (isMac && mod && k === "ArrowUp") prefix && load(parentPrefix, false);
    else if (isMac && mod && (k === "ArrowDown" || k.toLowerCase() === "o")) openSelection();
    else if (!isMac && e.altKey && k === "ArrowUp") prefix && load(parentPrefix, false);
    else if (!isMac && !e.altKey && !mod && k === "Backspace") prefix && load(parentPrefix, false);
    else if (k === "ArrowDown" && !mod && !e.altKey) moveCursor(1, e.shiftKey);
    else if (k === "ArrowUp" && !mod && !e.altKey) moveCursor(-1, e.shiftKey);
    else if (isMac ? mod && k.toLowerCase() === "i" : e.altKey && k === "Enter") showProperties();
    else if (!isMac && k === "Enter" && !e.altKey && !mod) openSelection();
    else if (isMac ? k === "Enter" && !mod : k === "F2") runIfEnabled(commands().rename);
    else if (isMac ? (mod && k === "Backspace") || k === "Delete" : k === "Delete") runIfEnabled(commands().delete);
    else handled = false;
    if (handled) e.preventDefault();
  }

  // ---------- drag and drop ----------

  /** Folder under a Finder/Explorer drop, if it is over this pane. */
  let uploadTarget = $state<string | null>(null);

  function dropTargetAt(pos: { x: number; y: number }): string | null {
    // Tauri labels the position "physical", but on macOS wry passes view
    // points (already CSS pixels) unconverted; Windows gives real physical
    // pixels. Guessing the scale made Retina drops land on the left pane.
    const scale = isMac ? 1 : devicePixelRatio;
    const el = document.elementFromPoint(pos.x / scale, pos.y / scale) as HTMLElement | null;
    const pane = el?.closest<HTMLElement>("[data-pane]")?.dataset.pane;
    // Not over any pane (toolbar, transfer panel): the active pane takes it.
    if (!el || !pane) return active ? prefix : null;
    if (pane !== paneKey) return null;
    return el.closest<HTMLElement>("[data-drop-prefix]")?.dataset.dropPrefix ?? prefix;
  }

  let unlistenDrop: (() => void) | null = null;
  let destroyed = false;
  let unlistenDragOut: (() => void) | null = null;
  let unregister: (() => void) | null = null;
  let unsubscribe: (() => void) | null = null;
  onMount(async () => {
    unregister = registerPane({
      key: paneKey,
      order: () => order,
      location: () => ({ accountId, container, prefix }),
      drop: (src, destPrefix, mode) => pasteItems(src.container, src.blobs, src.folders, mode, destPrefix),
    });
    unsubscribe = onContentChanged((a, c) => {
      if (a === accountId && c === container) scheduleRefresh();
    });
    // The listeners arrive asynchronously; if the pane was closed (or its
    // container changed) meanwhile, remove them at once instead of leaking.
    const keep = (unlisten: () => void) => {
      if (destroyed) {
        unlisten();
        return null;
      }
      return unlisten;
    };
    unlistenDragOut = keep(
      await api.onDragOutEnded(() => {
        draggingOut = false;
        dragging = false;
      }),
    );
    if (destroyed) return;
    const unlisten = await getCurrentWebview().onDragDropEvent((e) => {
      // Our own files dragged out (and maybe back over the window) aren't uploads.
      if (draggingOut) return;
      const p = e.payload;
      if (p.type === "enter" || p.type === "over") {
        uploadTarget = dropTargetAt(p.position);
        dragging = uploadTarget !== null;
      } else if (p.type === "leave") {
        dragging = false;
        uploadTarget = null;
      } else if (p.type === "drop") {
        const target = dropTargetAt(p.position);
        dragging = false;
        uploadTarget = null;
        if (target !== null) uploadPaths(p.paths, target);
      }
    });
    unlistenDrop = keep(unlisten);
  });
  onDestroy(() => {
    destroyed = true;
    unregister?.();
    unsubscribe?.();
    if (drag.src?.paneKey === paneKey) endDrag();
    unlistenDrop?.();
    unlistenDragOut?.();
    if (refreshTimer) clearTimeout(refreshTimer);
    lastMenu?.close().catch(() => {});
  });
</script>

<svelte:window onkeydown={onKeydown} onkeyup={(e) => drag.src?.paneKey === paneKey && trackDrag(e)}
  onpointermove={onPointerMove} onpointerup={onPointerUp} />

<nav class="crumbs" aria-label="Path">
  <button class="link" onclick={onback}>Containers</button>
  <span class="sep">/</span>
  <button class="link" onclick={() => load("", false)} disabled={prefix === ""} data-drop-prefix=""
    class:drop-over={isDropOver("")}>{container}</button>
  {#each crumbs as c}
    <span class="sep">/</span>
    <button class="link" onclick={() => load(c.prefix, false)} disabled={c.prefix === prefix} data-drop-prefix={c.prefix}
      class:drop-over={isDropOver(c.prefix)}>{c.name}</button>
  {/each}
</nav>

<div class="actions">
  {#if showDeleted && purgeBlockedReason}<span class="muted small">{purgeBlockedReason}</span>{/if}
  <span class="spacer"></span>
  <label class="toggle-deleted" title={policy?.recycleBin ? "Deleted items are in the recycle bin on the web" : policy?.known && !policy.softDeleteEnabled ? "Soft delete is off for this account" : ""}>
    <input type="checkbox" checked={showDeleted} onchange={toggleDeleted} disabled={working} /> Show deleted
  </label>
</div>
{#if planning || working || notice}
  <p class="status muted">{planning ? "Preparing…" : working ? "Working…" : notice}</p>
{/if}

{#if error}
  <p class="error">{error}</p>
{/if}

<div class="summary muted">
  {#if loading}
    Loading…
  {:else}
    {plural(folders.length, "folder")} · {plural(blobs.length, "file")}{blobs.length > 0 ? ` · ${formatSize(filesBytes)}` : ""}{nextMarker
      ? " · more available"
      : ""}
  {/if}
</div>

<div class="drop" class:dragging class:drop-over={isDropOver(prefix)} role="presentation"
  oncontextmenu={backgroundContextMenu} data-drop-prefix={prefix}>
  {#if dragging}
    <div class="drop-hint">Drop to upload to <strong>{container}/{uploadTarget ?? prefix}</strong></div>
  {/if}
  <table bind:this={tableEl}>
    <thead>
      <tr>
        <th class="check">
          <input type="checkbox" aria-label="Select all" checked={allSelected} onchange={toggleAll}
            disabled={folders.length + blobs.length === 0} />
        </th>
        <th class="name">Name</th>
        <th class="num">Size</th>
        <th class="col-mod">Modified</th>
        <th class="col-type">Type</th>
        <th class="col-tier">Tier</th>
      </tr>
    </thead>
    <tbody>
      {#if prefix !== ""}
        <tr class="row folder" data-drop-prefix={parentPrefix} class:drop-over={isDropOver(parentPrefix)}>
          <td class="check"></td>
          <td class="name"><button class="link" onclick={() => load(parentPrefix, false)}>⬑ ..</button></td>
          <td></td><td class="col-mod"></td><td class="col-type"></td><td class="col-tier"></td>
        </tr>
      {/if}
      {#each folders as f (f)}
        {@const it: Item = { kind: "folder", key: f }}
        <tr class="row folder" class:selected={selFolders.has(f)} class:cut={cutKeys.has(f)} data-key={f}
          data-drop-prefix={f} class:drop-over={isDropOver(f)} onpointerdown={(e) => rowPointerDown(e, it)}
          onclick={(e) => rowClick(e, it)} ondblclick={(e) => rowDblClick(e, it)} oncontextmenu={(e) => rowContextMenu(e, it)}>
          <td class="check">
            <input type="checkbox" aria-label={`Select folder ${leaf(f)}`} checked={selFolders.has(f)}
              onchange={() => (selFolders = toggle(selFolders, f))} />
          </td>
          <td class="name" title={f}>📁 <span class="fname">{leaf(f)}</span></td>
          {#if folderStats[f] === undefined}
            <td class="num muted">…</td>
            <td class="col-mod"></td>
            <td class="muted col-type">Folder</td>
          {:else if folderStats[f] === "error"}
            <td class="num muted" title="Couldn't read this folder's size">—</td>
            <td class="col-mod"></td>
            <td class="muted col-type">Folder</td>
          {:else}
            {@const s = folderStats[f] as FolderStats}
            {@const more = s.truncated ? "≥ " : ""}
            <td class="num" title={s.truncated ? "Stopped counting at 100,000 files" : ""}>{more}{formatSize(s.bytes)}</td>
            <td class="col-mod">{s.lastModifiedMs != null ? dateFmt.format(new Date(s.lastModifiedMs)) : ""}</td>
            <td class="muted col-type">Folder · {more}{plural(s.files, "file")}</td>
          {/if}
          <td class="col-tier"></td>
        </tr>
      {/each}
      {#each blobs as b (b.name + (b.deleted ? "#deleted" : ""))}
        {@const it: Item = { kind: "file", key: b.name, blob: b }}
        <tr class="row" class:selected={selFiles.has(b.name)} class:deleted={b.deleted} class:cut={!b.deleted && cutKeys.has(b.name)}
          data-key={b.name} onpointerdown={(e) => rowPointerDown(e, it)}
          onclick={(e) => rowClick(e, it)} ondblclick={(e) => rowDblClick(e, it)} oncontextmenu={(e) => rowContextMenu(e, it)}>
          <td class="check">
            <input type="checkbox" aria-label={`Select ${leaf(b.name)}`} checked={selFiles.has(b.name)}
              disabled={showDeleted && !b.deleted}
              onchange={() => (selFiles = toggle(selFiles, b.name))} />
          </td>
          <td class="name" title={b.name}>{b.isDirectory ? "📁" : "📄"} <span class="fname">{leaf(b.name)}</span></td>
          <td class="num">{b.isDirectory ? "" : formatSize(b.size)}</td>
          <td class="col-mod">
            {#if b.deleted}
              <span class="deleted-tag">Deleted{b.remainingRetentionDays != null ? ` · ${b.remainingRetentionDays} day${b.remainingRetentionDays === 1 ? "" : "s"} left` : ""}</span>
            {:else}
              {b.lastModifiedMs != null ? dateFmt.format(new Date(b.lastModifiedMs)) : ""}
            {/if}
          </td>
          <td class="muted col-type">{b.contentType ?? ""}</td>
          <td class="muted col-tier">{b.accessTier ?? ""}</td>
        </tr>
      {/each}
      {#if !loading && folders.length === 0 && blobs.length === 0 && !error}
        <tr><td colspan="6" class="muted empty">This folder is empty. Drop files here to upload.</td></tr>
      {/if}
    </tbody>
  </table>
</div>

{#if nextMarker && !loading}
  <div class="footer">
    <button class="secondary" onclick={() => load(prefix, true)}>Load more</button>
  </div>
{/if}

{#if prompt === "rename" && renameTarget}
  <PromptDialog
    title={renameTarget.endsWith("/") ? "Rename folder" : "Rename file"}
    label="New name"
    initial={leaf(renameTarget)}
    confirmText="Rename"
    hint={renameTarget.endsWith("/")
      ? "Accounts with a hierarchical namespace rename the folder instantly. Other accounts copy every file inside to the new name, then delete the originals."
      : "Accounts with a hierarchical namespace rename instantly. Other accounts copy the file to the new name, then delete the original."}
    onsubmit={doRename}
    oncancel={() => (prompt = null)}
  />
{:else if prompt === "newFolder"}
  <PromptDialog
    title="New folder"
    label="Folder name"
    placeholder="e.g. Reports"
    confirmText="Create"
    hint={`Created in ${container}/${prefix}. Accounts without a hierarchical namespace store it as an empty .keep placeholder, because their folders only exist while they contain a blob.`}
    onsubmit={doNewFolder}
    oncancel={() => (prompt = null)}
  />
{/if}

{#if confirmMode}
  <DeleteDialog
    mode={confirmMode}
    files={confirmMode === "purge" ? selDeletedFiles : selFiles.size}
    folders={selFolders.size}
    {policy}
    onconfirm={() => runBulk(confirmMode === "purge" ? "purge" : "delete")}
    oncancel={() => (confirmMode = null)}
  />
{/if}

{#if propsTarget}
  <PropertiesDialog {accountId} {container} target={propsTarget} onclose={() => (propsKey = null)} />
{/if}

{#if conflict}
  <ConflictDialog
    name={conflict.name}
    kind={conflict.kind}
    remaining={conflict.remaining}
    onchoose={(choice, applyAll) => conflict?.resolve({ choice, applyAll })}
  />
{/if}

<style>
  .crumbs {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px;
    margin: 12px 0 8px;
  }
  .sep {
    color: var(--muted);
    padding: 0 2px;
  }
  .link {
    background: none;
    border: none;
    padding: 2px 4px;
    color: var(--accent);
    text-align: left;
  }
  .link:disabled {
    color: var(--text);
    opacity: 1;
    font-weight: 600;
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin-bottom: 10px;
  }
  .spacer {
    flex: 1;
  }
  .toggle-deleted {
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--muted);
  }
  .status {
    margin: -4px 0 8px;
    white-space: pre-wrap;
  }
  .small {
    font-size: 0.8rem;
  }
  :global(button.danger-text) {
    color: var(--danger);
  }
  .row.deleted .fname {
    text-decoration: line-through;
    color: var(--muted);
  }
  .deleted-tag {
    color: var(--danger);
    font-size: 0.85rem;
  }
  .drop {
    position: relative;
    border-radius: 8px;
  }
  .drop.dragging {
    outline: 2px dashed var(--accent);
    outline-offset: 2px;
  }
  .drop-hint {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    background: color-mix(in srgb, var(--panel) 85%, transparent);
    z-index: 1;
    border-radius: 8px;
    pointer-events: none;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 8px;
    overflow: hidden;
  }
  th,
  td {
    padding: 6px 10px;
    text-align: left;
    border-bottom: 1px solid var(--border);
    white-space: nowrap;
  }
  th {
    font-weight: 600;
    font-size: 0.8rem;
    color: var(--muted);
    background: var(--bg);
  }
  .check {
    width: 28px;
    padding-right: 0;
  }
  td.name {
    max-width: 420px;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .row {
    cursor: default;
    user-select: none;
    -webkit-user-select: none;
  }
  .row:hover {
    background: var(--bg);
  }
  .row.selected {
    background: color-mix(in srgb, var(--accent) 18%, transparent);
  }
  .row.cut td:not(.check) {
    opacity: 0.45;
  }
  tr.drop-over,
  .link.drop-over {
    background: color-mix(in srgb, var(--accent) 22%, transparent);
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
  .drop.drop-over {
    outline: 2px dashed var(--accent);
    outline-offset: 2px;
  }
  /* Narrow panes (see Pane.svelte's container) drop the less important columns. */
  @container pane (max-width: 720px) {
    .col-type,
    .col-tier {
      display: none;
    }
  }
  @container pane (max-width: 460px) {
    .col-mod {
      display: none;
    }
  }
  .num {
    text-align: right;
  }
  .muted {
    color: var(--muted);
  }
  .empty {
    text-align: center;
    padding: 24px;
  }
  .summary {
    margin: 0 0 6px;
    font-size: 0.85rem;
  }
  .footer {
    display: flex;
    justify-content: center;
    align-items: center;
    margin-top: 8px;
  }
  .error {
    color: var(--danger);
    white-space: pre-wrap;
  }
</style>
