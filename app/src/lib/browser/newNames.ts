// New names for many items at once.
import { leaf } from "$lib/shared/paths";

export type Rule =
  | { kind: "replace"; find: string; by: string; matchCase: boolean }
  | { kind: "add"; before: string; after: string }
  /** `start` is text: "001" also says how long the numbers are. */
  | { kind: "number"; base: string; start: string };

/** "report.pdf" -> ["report", ".pdf"]; folders and ".env" have no extension. */
function split(key: string): [string, string] {
  const name = leaf(key);
  const dot = key.endsWith("/") ? -1 : name.lastIndexOf(".");
  return dot > 0 ? [name.slice(0, dot), name.slice(dot)] : [name, ""];
}

const escaped = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/** The new names of `keys` (blob names and folder prefixes), in the same order. Extensions stay. */
export function newNames(keys: string[], rule: Rule): string[] {
  if (rule.kind === "replace") {
    if (!rule.find) return keys.map(leaf);
    const pattern = new RegExp(escaped(rule.find), rule.matchCase ? "g" : "gi");
    return keys.map((k) => {
      const [name, ext] = split(k);
      return name.replace(pattern, () => rule.by) + ext;
    });
  }
  if (rule.kind === "add") {
    return keys.map((k) => {
      const [name, ext] = split(k);
      return rule.before + name + rule.after + ext;
    });
  }
  if (!/^\d{1,9}$/.test(rule.start)) return keys.map(leaf);
  const first = Number(rule.start);
  return keys.map((k, i) => rule.base + String(first + i).padStart(rule.start.length, "0") + split(k)[1]);
}

/** What is wrong with each name, or "". `keys` and `names` go together. */
export function problems(keys: string[], names: string[]): string[] {
  const full = keys.map((k, i) => k.slice(0, k.replace(/\/$/, "").lastIndexOf("/") + 1) + names[i].trim() + (k.endsWith("/") ? "/" : ""));
  const seen = new Map<string, number>();
  for (const f of full) seen.set(f, (seen.get(f) ?? 0) + 1);
  return names.map((n, i) => {
    const t = n.trim();
    if (!t) return "empty";
    if (/[/\\]/.test(t) || t === "." || t === "..") return "not allowed";
    return (seen.get(full[i]) ?? 0) > 1 ? "used twice" : "";
  });
}
