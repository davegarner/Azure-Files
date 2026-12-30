// Which rows of a folder are shown, and in what order.
import type { BlobEntry, FolderStats } from "$lib/api";
import { leaf } from "$lib/shared/paths";

export type SortKey = "name" | "size" | "modified" | "type" | "tier";

export interface Sort {
  by: SortKey;
  descending: boolean;
}

/** The order the services list in, so it needs no other pages. */
export const DEFAULT_SORT: Sort = { by: "name", descending: false };

export const isDefaultSort = (s: Sort) => s.by === DEFAULT_SORT.by && s.descending === DEFAULT_SORT.descending;

/** Click on a column: sort by it, or turn the order round. */
export function nextSort(s: Sort, by: SortKey): Sort {
  if (s.by === by) return { by, descending: !s.descending };
  // Biggest and newest first is what people look for.
  return { by, descending: by === "size" || by === "modified" };
}

const names = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });

/** Items whose own name contains `filter`, ignoring case. */
export function filterByName<T>(list: T[], filter: string, nameOf: (t: T) => string): T[] {
  const f = filter.trim().toLowerCase();
  return f === "" ? list : list.filter((t) => leaf(nameOf(t)).toLowerCase().includes(f));
}

type Value = string | number | null | undefined;

/** Unknown values go last in both directions; equal ones are in name order. */
function sorted<T>(list: T[], descending: boolean, valueOf: (t: T) => Value, nameOf: (t: T) => string): T[] {
  const sign = descending ? -1 : 1;
  const missing = (v: Value) => v === null || v === undefined || v === "";
  return list
    .map((t) => ({ t, v: valueOf(t), n: leaf(nameOf(t)) }))
    .sort((a, b) => {
      if (missing(a.v) || missing(b.v)) return Number(missing(a.v)) - Number(missing(b.v)) || names.compare(a.n, b.n);
      const c = typeof a.v === "number" ? a.v - (b.v as number) : names.compare(a.v as string, b.v as string);
      return c * sign || names.compare(a.n, b.n);
    })
    .map((x) => x.t);
}

export function sortBlobs(list: BlobEntry[], s: Sort): BlobEntry[] {
  if (isDefaultSort(s)) return list;
  const value: Record<SortKey, (b: BlobEntry) => Value> = {
    name: (b) => leaf(b.name),
    size: (b) => b.size,
    modified: (b) => b.lastModifiedMs,
    type: (b) => b.contentType,
    tier: (b) => b.accessTier,
  };
  return sorted(list, s.descending, value[s.by], (b) => b.name);
}

/**
 * Folders always come before files. By size or date they are sorted only once
 * all totals are in, so rows don't jump about while folders are counted.
 */
export function sortFolders(list: string[], s: Sort, stats: Record<string, FolderStats | "error">): string[] {
  const name = (f: string) => f;
  if (s.by === "name") return s.descending ? sorted(list, true, leaf, name) : list;
  if ((s.by !== "size" && s.by !== "modified") || list.some((f) => stats[f] === undefined)) return list;
  const value = (f: string) => {
    const t = stats[f];
    return t === "error" ? null : s.by === "size" ? t.bytes : t.lastModifiedMs;
  };
  return sorted(list, s.descending, value, name);
}
