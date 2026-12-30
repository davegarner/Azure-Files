// Pairs of folders that were synced before, saved across restarts, so that
// syncing them again takes one click. Only addresses and a date.
import type { SyncDirection } from "$lib/api";
import type { PaneLocation } from "./panes.svelte";

export interface SyncPair extends PaneLocation {
  /** The folder on this computer. */
  dir: string;
  /** Which way it went the last time. */
  direction: SyncDirection;
  lastMs: number;
}

const STORAGE_KEY = "syncs.v1";

const isPair = (p: unknown): p is SyncPair => {
  const o = p as SyncPair | null;
  return (
    [o?.accountId, o?.container, o?.prefix, o?.dir].every((v) => typeof v === "string") &&
    (o?.direction === "up" || o?.direction === "down") &&
    typeof o.lastMs === "number"
  );
};

function load(): SyncPair[] {
  try {
    const list: unknown = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "[]");
    return Array.isArray(list) ? list.filter(isPair) : [];
  } catch {
    return [];
  }
}

/** The one synced last comes first. */
export const syncs = $state({ pairs: load() });

type Folders = PaneLocation & { dir: string };
const same = (a: Folders, b: Folders) =>
  a.dir === b.dir && a.accountId === b.accountId && a.container === b.container && a.prefix === b.prefix;

function set(pairs: SyncPair[]) {
  syncs.pairs = pairs;
  localStorage.setItem(STORAGE_KEY, JSON.stringify(pairs));
}

export const findSync = (f: Folders): SyncPair | undefined => syncs.pairs.find((p) => same(p, f));

/** Two folders have one pair, whichever way they were synced. */
export const rememberSync = (pair: SyncPair) => set([pair, ...syncs.pairs.filter((p) => !same(p, pair))]);

export const forgetSync = (pair: SyncPair) => set(syncs.pairs.filter((p) => !same(p, pair)));

/** Drop the pairs of an account that was removed. */
export const forgetSyncs = (accountId: string) => set(syncs.pairs.filter((p) => p.accountId !== accountId));
