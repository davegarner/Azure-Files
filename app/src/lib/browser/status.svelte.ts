import { toError, type CommandError } from "$lib/api";

/** What a pane is doing and how the last action went. */
export class Status {
  error = $state("");
  notice = $state("");
  /** Working out what an action will do. */
  planning = $state(false);
  /** Changing something. */
  working = $state(false);
  readonly #onsignin: (e: CommandError) => void;

  constructor(onsignin: (e: CommandError) => void) {
    this.#onsignin = onsignin;
  }

  get busy(): boolean {
    return this.planning || this.working;
  }

  /** Forget the last outcome, before a new action. */
  clear() {
    this.error = "";
    this.notice = "";
  }

  /** Sign-in errors go to the pane (it offers Sign in); others show here. */
  fail(e: unknown) {
    const err = toError(e);
    if (err.code === "sign_in_required") this.#onsignin(err);
    else this.error = err.message;
  }

  /** Show the first few failures of a bulk action, one per line. */
  failures(failed: { name: string; error: string }[]) {
    this.error = failed
      .slice(0, 5)
      .map((f) => `${f.name}: ${f.error}`)
      .join("\n");
  }
}
