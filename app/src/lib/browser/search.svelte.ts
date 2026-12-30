import { api } from "$lib/api";
import type { Listing, Place } from "./listing.svelte";
import type { Status } from "./status.svelte";

/** Stop here: more rows than this are no help, and slow to show. */
const MAX_RESULTS = 2000;
/** After a change, search again by itself only when it was this little work. */
const QUIET_REPEAT_MAX = 20_000;

/**
 * Search by name in everything under a folder. Results replace the rows of the
 * listing, so all actions on files work on them.
 */
export class Search {
  /** What is being shown; null = the folder itself. */
  current = $state<{ query: string; prefix: string } | null>(null);
  running = $state(false);
  /** Names looked at so far. */
  scanned = $state(0);
  /** Why it ended before looking everywhere. */
  incomplete = $state<"stopped" | "limit" | "error" | null>(null);
  /** Something changed since; the results may be out of date. */
  stale = $state(false);

  readonly #place: Place;
  readonly #status: Status;
  readonly #listing: Listing;
  /** Bumped by every new search and by closing, so an older one stops. */
  #run = 0;

  constructor(place: Place, status: Status, listing: Listing) {
    this.#place = place;
    this.#status = status;
    this.#listing = listing;
  }

  async start(query: string, prefix: string) {
    const q = query.trim();
    if (q === "") return;
    const run = ++this.#run;
    const { accountId, container } = this.#place;
    this.current = { query: q, prefix };
    this.running = true;
    this.scanned = 0;
    this.incomplete = null;
    this.stale = false;
    this.#status.clear();
    this.#listing.showResults([]);
    let marker: string | null = null;
    let found = 0;
    try {
      do {
        const page = await api.searchPage(accountId, container, prefix, q, marker);
        if (run !== this.#run) return;
        this.scanned += page.scanned;
        const room = MAX_RESULTS - found;
        if (page.matches.length > 0) this.#listing.addResults(page.matches.slice(0, room));
        found += Math.min(page.matches.length, room);
        marker = page.nextMarker;
        if (page.matches.length > room || (found === MAX_RESULTS && marker !== null)) {
          this.incomplete = "limit";
          return;
        }
      } while (marker !== null);
    } catch (e) {
      if (run !== this.#run) return;
      this.incomplete = "error";
      this.#status.fail(e);
    } finally {
      if (run === this.#run) this.running = false;
    }
  }

  /** Keep what was found so far. */
  stop = () => {
    if (!this.running) return;
    this.#run++;
    this.running = false;
    this.incomplete = "stopped";
  };

  again = () => {
    if (this.current) void this.start(this.current.query, this.current.prefix); // reports its own errors
  };

  /** Something in the container changed. */
  changed() {
    if (!this.running && this.incomplete === null && this.scanned <= QUIET_REPEAT_MAX) this.again();
    else this.stale = true;
  }

  /** The listing shows a folder again. */
  closed() {
    this.#run++;
    this.current = null;
    this.running = false;
  }
}
