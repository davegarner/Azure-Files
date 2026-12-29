// Blob names and folder prefixes: "/"-separated, folders end in "/".

/** Last segment of a blob name or folder prefix. */
export function leaf(full: string): string {
  const trimmed = full.endsWith("/") ? full.slice(0, -1) : full;
  return trimmed.slice(trimmed.lastIndexOf("/") + 1);
}

/** The folder an item is in ("" at the container root). */
export function parentOf(key: string): string {
  const t = key.endsWith("/") ? key.slice(0, -1) : key;
  const i = t.lastIndexOf("/");
  return i < 0 ? "" : t.slice(0, i + 1);
}

export interface Crumb {
  name: string;
  prefix: string;
}

/** Every folder on the way to `prefix`, outermost first. */
export function crumbsOf(prefix: string): Crumb[] {
  return prefix
    .split("/")
    .filter((s) => s !== "")
    .map((name, i, all) => ({ name, prefix: all.slice(0, i + 1).join("/") + "/" }));
}
