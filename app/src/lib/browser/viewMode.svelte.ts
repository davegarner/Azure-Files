// Which panes show their files as a grid, saved across restarts.

const STORAGE_KEY = "view.v1";

function load(): string[] {
  try {
    const s = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "{}");
    return Array.isArray(s.grid) ? s.grid.filter((k: unknown) => typeof k === "string") : [];
  } catch {
    return [];
  }
}

let grid = $state(load());

export const showsGrid = (paneKey: string): boolean => grid.includes(paneKey);

export function setGrid(paneKey: string, on: boolean) {
  grid = [...grid.filter((k) => k !== paneKey), ...(on ? [paneKey] : [])];
  localStorage.setItem(STORAGE_KEY, JSON.stringify({ grid }));
}
