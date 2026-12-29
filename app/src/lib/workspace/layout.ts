// The workspace layout (panes and where each points), saved across restarts.

export type Layout = 1 | 2 | 3 | 4;

export interface PaneState {
  accountId: string | null;
  container: string | null;
  prefix: string;
}

export interface Workspace {
  layout: Layout;
  /** Index of the pane that has the keyboard. */
  active: number;
  /** Always MAX_PANES long; the first `layout` are shown. */
  panes: PaneState[];
}

const MAX_PANES = 4;
const STORAGE_KEY = "workspace.v1";

export const LAYOUTS: { n: Layout; icon: string; title: string }[] = [
  { n: 1, icon: "▢", title: "One pane" },
  { n: 2, icon: "◫", title: "Two panes side by side" },
  { n: 3, icon: "⫼", title: "Three columns" },
  { n: 4, icon: "⊞", title: "Four panes (2 × 2)" },
];

export const emptyPane = (): PaneState => ({ accountId: null, container: null, prefix: "" });

/** Saved layout, or defaults when missing/unreadable. */
export function loadWorkspace(): Workspace {
  const fallback: Workspace = { layout: 1, active: 0, panes: Array.from({ length: MAX_PANES }, emptyPane) };
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return fallback;
    const s = JSON.parse(raw);
    const layout = [1, 2, 3, 4].includes(s.layout) ? (s.layout as Layout) : 1;
    const panes: PaneState[] = Array.from({ length: MAX_PANES }, (_, i) => {
      const p = s.panes?.[i];
      return {
        accountId: typeof p?.accountId === "string" ? p.accountId : null,
        container: typeof p?.container === "string" ? p.container : null,
        prefix: typeof p?.prefix === "string" ? p.prefix : "",
      };
    });
    const active = Number.isInteger(s.active) && s.active >= 0 && s.active < layout ? s.active : 0;
    return { layout, active, panes };
  } catch {
    return fallback;
  }
}

export function saveWorkspace(w: Workspace) {
  localStorage.setItem(STORAGE_KEY, JSON.stringify(w));
}
