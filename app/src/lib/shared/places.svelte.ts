// Favourite and recently visited folders, saved across restarts. They are
// only addresses: a folder deleted since then just shows as empty.
import type { PaneLocation } from "./panes.svelte";

export type Place = PaneLocation;

const STORAGE_KEY = "places.v1";
const MAX_RECENT = 10;

const isPlace = (p: unknown): p is Place => {
  const o = p as Place | null;
  return typeof o?.accountId === "string" && typeof o.container === "string" && typeof o.prefix === "string";
};

function load(): { favourites: Place[]; recent: Place[] } {
  try {
    const s = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "{}");
    const list = (v: unknown) => (Array.isArray(v) ? v.filter(isPlace) : []);
    return { favourites: list(s.favourites), recent: list(s.recent).slice(0, MAX_RECENT) };
  } catch {
    return { favourites: [], recent: [] };
  }
}

export const places = $state(load());

const save = () => localStorage.setItem(STORAGE_KEY, JSON.stringify(places));
const same = (a: Place, b: Place) => a.accountId === b.accountId && a.container === b.container && a.prefix === b.prefix;

export const isFavourite = (p: Place): boolean => places.favourites.some((f) => same(f, p));

export function toggleFavourite(p: Place) {
  places.favourites = isFavourite(p)
    ? places.favourites.filter((f) => !same(f, p))
    : [...places.favourites, { accountId: p.accountId, container: p.container, prefix: p.prefix }];
  save();
}

/** Note a visit. Going deeper replaces the folders passed on the way. */
export function visited(p: Place) {
  const last = places.recent[0];
  const passing = last && last.accountId === p.accountId && last.container === p.container && p.prefix.startsWith(last.prefix);
  const others = (passing ? places.recent.slice(1) : places.recent).filter((r) => !same(r, p));
  places.recent = [{ accountId: p.accountId, container: p.container, prefix: p.prefix }, ...others].slice(0, MAX_RECENT);
  save();
}

/** Drop the places of an account that was removed. */
export function forgetAccount(accountId: string) {
  places.favourites = places.favourites.filter((p) => p.accountId !== accountId);
  places.recent = places.recent.filter((p) => p.accountId !== accountId);
  save();
}
