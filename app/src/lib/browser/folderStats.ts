// Folder totals are recursive listings (up to 20 pages of 5000 blobs each),
// so requests are shared by every pane: identical requests already running
// are reused, and at most MAX_IN_FLIGHT run at once across the app.
import { api, type FolderStats } from "$lib/api";

const MAX_IN_FLIGHT = 8;
let running = 0;
const waiting: (() => void)[] = [];
const inFlight = new Map<string, Promise<FolderStats>>();

async function withSlot<T>(fn: () => Promise<T>): Promise<T> {
  if (running >= MAX_IN_FLIGHT) await new Promise<void>((resolve) => waiting.push(resolve));
  running++;
  try {
    return await fn();
  } finally {
    running--;
    waiting.shift()?.();
  }
}

/** Totals for `prefix`; rejects like `api.folderStats`. */
export function folderStats(accountId: string, container: string, prefix: string): Promise<FolderStats> {
  const key = JSON.stringify([accountId, container, prefix]);
  let p = inFlight.get(key);
  if (!p) {
    p = withSlot(() => api.folderStats(accountId, container, prefix)).finally(() => inFlight.delete(key));
    inFlight.set(key, p);
  }
  return p;
}
