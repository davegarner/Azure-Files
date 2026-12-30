<script lang="ts">
  // Button bar under the title bar. Runs commands on the active pane; what is
  // enabled comes from that pane (the same rules as its right-click menu).
  import type { Command, CommandId, Commands } from "$lib/shared/commands";
  import { isMac } from "$lib/shared/platform";

  let { commands, multiPane }: { commands: Commands; multiPane: boolean } = $props();

  interface Button {
    id: CommandId;
    label: string;
    /** Tooltip; the shortcut is added after it. */
    tip: string;
    keys?: { mac?: string; win?: string };
    icon: string[];
    danger?: boolean;
  }

  // 24×24 outline icons, drawn with the current text colour.
  const circle = (cx: number, cy: number, r: number) => `M${cx + r} ${cy}a${r} ${r} 0 1 1-${2 * r} 0a${r} ${r} 0 1 1 ${2 * r} 0`;
  const folder = "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z";
  const tray = "M4 15v4a1 1 0 0 0 1 1h14a1 1 0 0 0 1-1v-4";
  const sheet = "M9 9h10a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H9a1 1 0 0 1-1-1V10a1 1 0 0 1 1-1z";
  const sheetBehind = "M5 15H4a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h10a1 1 0 0 1 1 1v1";
  const bin = "M4 7h16M6 7l1 12a1 1 0 0 0 1 1h8a1 1 0 0 0 1-1l1-12M9 7V4h6v3";

  const NAV: Button[] = [
    { id: "up", label: "Up", tip: "Enclosing folder", keys: { mac: "⌘↑", win: "Alt+↑" }, icon: ["M12 19V5", "M5 12l7-7 7 7"] },
    { id: "refresh", label: "Refresh", tip: "Refresh", icon: ["M20 12a8 8 0 1 1-2.3-5.6L20 8.7", "M20 4v4.7h-4.7"] },
  ];
  const TRANSFER: Button[] = [
    { id: "newFolder", label: "New Folder", tip: "New folder", icon: [folder, "M12 10v6", "M9 13h6"] },
    { id: "upload", label: "Upload", tip: "Upload files", icon: ["M12 15V4", "M7 9l5-5 5 5", tray] },
    { id: "uploadFolder", label: "Upload Folder", tip: "Upload a folder", icon: [folder, "M12 16v-5", "M9.5 13.5 12 11l2.5 2.5"] },
    { id: "download", label: "Download", tip: "Download selected items", icon: ["M12 4v11", "M7 10l5 5 5-5", tray] },
    { id: "sync", label: "Sync", tip: "Sync this folder with one on this computer",
      icon: ["M4 9h15", "M15 5l4 4-4 4", "M20 16H5", "M9 12.5 5.5 16 9 19.5"] },
  ];
  const EDIT: Button[] = [
    { id: "cut", label: "Cut", tip: "Cut", keys: { mac: "⌘X", win: "Ctrl+X" }, icon: [circle(6, 6, 3), circle(6, 18, 3), "M8.2 8.2 20 20", "M8.2 15.8 20 4"] },
    { id: "copy", label: "Copy", tip: "Copy", keys: { mac: "⌘C", win: "Ctrl+C" }, icon: [sheet, sheetBehind] },
    { id: "paste", label: "Paste", tip: "Paste into this folder", keys: { mac: "⌘V", win: "Ctrl+V" },
      icon: ["M9 3h6v3H9z", "M15 4.5h3a1 1 0 0 1 1 1V20a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V5.5a1 1 0 0 1 1-1h3"] },
    { id: "duplicate", label: "Duplicate", tip: "Duplicate", keys: { mac: "⌘D" }, icon: [sheet, sheetBehind, "M14 12v6", "M11 15h6"] },
  ];
  const ITEM: Button[] = [
    { id: "view", label: "View", tip: "Quick Look", keys: { mac: "Space" },
      icon: ["M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7S2 12 2 12z", circle(12, 12, 3)] },
    { id: "open", label: "Open", tip: "Open", keys: { mac: "⌘O", win: "Enter" },
      icon: ["M14 4h6v6", "M20 4l-9 9", "M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5"] },
    { id: "rename", label: "Rename", tip: "Rename", keys: { mac: "Return", win: "F2" }, icon: ["M4 20h4L19 9l-4-4L4 16z", "M13.5 6.5l4 4"] },
    { id: "share", label: "Share", tip: "Share a link", icon: [circle(6, 12, 2.5), circle(17, 6, 2.5), circle(17, 18, 2.5), "M8.2 10.8l6.6-3.6", "M8.2 13.2l6.6 3.6"] },
    { id: "properties", label: "Info", tip: "Properties", keys: { mac: "⌘I", win: "Alt+Enter" }, icon: [circle(12, 12, 9), "M12 11v5", "M12 8h.01"] },
    { id: "usage", label: "Breakdown", tip: "What takes up the space in the selected folder, or in this one",
      icon: ["M4 5h16", "M4 10h11", "M4 15h7", "M4 20h3"] },
  ];
  const DELETE: Button[] = [
    { id: "delete", label: "Delete", tip: "Delete", keys: { mac: "⌘⌫", win: "Delete" }, icon: [bin, "M10 11v6", "M14 11v6"], danger: true },
  ];
  const DELETED: Button[] = [
    { id: "restore", label: "Restore", tip: "Restore deleted items", icon: ["M4 12a8 8 0 1 0 2.3-5.6L4 8.7", "M4 4v4.7h4.7"] },
    { id: "purge", label: "Delete Forever", tip: "Delete permanently", icon: [bin, "M10 11l4 5", "M14 11l-4 5"], danger: true },
  ];
  const PANES: Button[] = [
    { id: "copyToPane", label: "Copy to Pane", tip: "Copy selected items to the next pane's folder", keys: { mac: "F5", win: "F5" },
      icon: ["M3 5a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v14a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1z", "M14 12h7", "M18 8.5l3.5 3.5-3.5 3.5"] },
    { id: "moveToPane", label: "Move to Pane", tip: "Move selected items to the next pane's folder", keys: { mac: "F6", win: "F6" },
      icon: ["M3 4v16", "M7 12h14", "M16 7l5 5-5 5"] },
    { id: "compare", label: "Compare", tip: "Compare this folder with the next pane's",
      icon: ["M4 4h6v16H4z", "M14 4h6v16h-6z", "M6 9h2", "M6 13h2", "M16 9h2"] },
  ];

  // Restore/Delete Forever replace Delete while a pane shows deleted items.
  const groups = $derived(
    [
      NAV,
      TRANSFER,
      EDIT,
      ITEM.filter((b) => b.id !== "view" || isMac),
      commands.restore ? DELETED : DELETE,
      multiPane ? PANES : [],
    ].filter((g) => g.length > 0),
  );

  function tooltip(b: Button, c: Command | undefined): string {
    const key = isMac ? b.keys?.mac : b.keys?.win;
    const base = key ? `${b.tip} (${key})` : b.tip;
    return c && !c.enabled && c.reason ? `${base} — ${c.reason}` : base;
  }
</script>

<div class="bar" role="toolbar" aria-label="Actions">
  {#each groups as group, gi (gi)}
    {#if gi > 0}<span class="divider" aria-hidden="true"></span>{/if}
    <div class="group">
      {#each group as b (b.id)}
        {@const c = commands[b.id]}
        <button class="tb" class:danger-text={b.danger} disabled={!c?.enabled} title={tooltip(b, c)}
          aria-label={c?.label ?? b.label} onclick={() => c?.enabled && c.run()}>
          <svg viewBox="0 0 24 24" aria-hidden="true">
            {#each b.icon as d}<path {d} />{/each}
          </svg>
          <span class="label">{c?.label ?? b.label}</span>
        </button>
      {/each}
    </div>
  {/each}
</div>

<style>
  .bar {
    container-type: inline-size;
    display: flex;
    align-items: center;
    gap: 2px;
    padding: 4px 8px;
    background: var(--sidebar);
    border-bottom: 1px solid var(--border);
    overflow-x: auto;
    scrollbar-width: none;
  }
  .group {
    display: flex;
    gap: 2px;
  }
  .divider {
    flex: none;
    width: 1px;
    height: 30px;
    margin: 0 6px;
    background: var(--border);
  }
  .tb {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 2px;
    min-width: 54px;
    padding: 4px 6px;
    border: 1px solid transparent;
    border-radius: 6px;
    background: transparent;
    color: var(--text);
    white-space: nowrap;
  }
  .tb:hover:not(:disabled) {
    background: color-mix(in srgb, var(--text) 8%, transparent);
  }
  .tb:active:not(:disabled) {
    background: color-mix(in srgb, var(--text) 14%, transparent);
  }
  .tb:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
  .tb:disabled {
    opacity: 0.38;
  }
  .tb.danger-text {
    color: var(--danger);
  }
  svg {
    width: 18px;
    height: 18px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.75;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .label {
    font-size: 11px;
    line-height: 1.2;
  }
  /* Narrow window: icons only (the tooltip still names each button). */
  @container (max-width: 900px) {
    .label {
      display: none;
    }
    .tb {
      min-width: 0;
      padding: 6px;
    }
    .divider {
      height: 22px;
      margin: 0 4px;
    }
  }
</style>
