import type { ConflictChoice, TransferKind } from "$lib/api";

export type ConflictKind = TransferKind | "rename" | "paste";

interface Answer {
  choice: ConflictChoice;
  applyAll: boolean;
}

/** Asks what to do about destinations that already exist, one at a time. */
export class Conflicts {
  /** The question on screen. */
  current = $state<{ name: string; kind: ConflictKind; remaining: number; resolve: (r: Answer) => void } | null>(null);

  /** The items to go ahead with; null = user cancelled everything. */
  async resolve<T extends { exists: boolean }>(items: T[], kind: ConflictKind, nameOf: (t: T) => string): Promise<T[] | null> {
    const total = items.filter((i) => i.exists).length;
    let seen = 0;
    let applyAll: ConflictChoice | null = null;
    const out: T[] = [];
    for (const it of items) {
      if (!it.exists) {
        out.push(it);
        continue;
      }
      let choice: ConflictChoice | null = applyAll;
      if (!choice) {
        const r = await new Promise<Answer>((resolve) => {
          this.current = { name: nameOf(it), kind, remaining: total - seen - 1, resolve };
        });
        this.current = null;
        if (r.choice === "cancel") return null;
        choice = r.choice;
        if (r.applyAll) applyAll = r.choice;
      }
      seen++;
      if (choice === "overwrite") out.push(it);
    }
    return out;
  }
}
