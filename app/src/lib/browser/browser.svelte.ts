import type { CommandError, TransferInfo } from "$lib/api";
import { onContentChanged, registerPane } from "$lib/shared/panes.svelte";
import { Conflicts } from "./conflicts.svelte";
import { Copy } from "./copy.svelte";
import { Edit } from "./edit.svelte";
import { FileDrag } from "./fileDrag.svelte";
import { Listing } from "./listing.svelte";
import { Open } from "./open";
import { RowDrag } from "./rowDrag.svelte";
import { Selection } from "./selection.svelte";
import { Status } from "./status.svelte";
import { Transfer } from "./transfer";

export interface BrowserProps {
  accountId: string;
  container: string;
  /** Identifies this pane for drops, F5/F6 and hit-testing. */
  paneKey: string;
  /** Position in the layout. */
  order: number;
  /** Only the active pane handles keyboard shortcuts. */
  active: boolean;
  /** Folder to show first (restored layout). */
  initialPrefix: string;
  onback: () => void;
  onerror: (e: CommandError) => void;
  /** The folder shown changed. */
  onnavigate: (prefix: string) => void;
}

/** Wait after an upload lands, so a batch causes one refresh. */
const UPLOAD_REFRESH_MS = 600;
/** Wait after a change made in any pane. */
const CHANGE_REFRESH_MS = 150;

/**
 * One container being browsed: builds the parts and connects them. Each part
 * is given only the others it uses; `props` is the component's live props.
 */
export class Browser {
  readonly props: Readonly<BrowserProps>;
  readonly status: Status;
  readonly listing: Listing;
  readonly selection: Selection;
  readonly conflicts = new Conflicts();
  readonly edit: Edit;
  readonly copy: Copy;
  readonly transfer: Transfer;
  readonly open: Open;
  readonly fileDrag: FileDrag;
  readonly rowDrag: RowDrag;
  #disconnect: (() => void)[] = [];

  constructor(props: Readonly<BrowserProps>) {
    this.props = props;
    const status = (this.status = new Status((e) => props.onerror(e)));
    const listing = (this.listing = new Listing(props, status, {
      replaced: () => this.selection.clear(),
      navigated: (prefix) => props.onnavigate(prefix),
    }));
    const selection = (this.selection = new Selection(listing));
    this.edit = new Edit(props, status, listing, selection, this.conflicts);
    const copy = (this.copy = new Copy(props, status, listing, selection, this.conflicts));
    const transfer = (this.transfer = new Transfer(props, status, listing, selection, this.conflicts));
    this.open = new Open(props, status, listing, selection);
    const fileDrag = (this.fileDrag = new FileDrag(props, status, listing, selection, (paths, target) =>
      transfer.upload(paths, target),
    ));
    this.rowDrag = new RowDrag(props, listing, selection, { source: () => copy.source(), out: fileDrag.startOut });
  }

  /** Go to the enclosing folder; false at the container root. */
  up(): boolean {
    if (!this.listing.prefix) return false;
    void this.listing.load(this.listing.parentPrefix); // reports its own errors
    return true;
  }

  /** Refresh (debounced) when an upload lands in the folder being viewed. */
  transferCompleted(t: TransferInfo) {
    if (t.kind !== "upload" || t.accountId !== this.props.accountId || t.container !== this.props.container) return;
    if (t.blobName.startsWith(this.listing.prefix)) this.listing.refreshSoon(UPLOAD_REFRESH_MS);
  }

  /** Join the workspace: take drops, and refresh when any pane changes this container. */
  connect() {
    const { props, listing } = this;
    this.#disconnect = [
      registerPane({
        key: props.paneKey,
        order: () => props.order,
        location: () => ({ accountId: props.accountId, container: props.container, prefix: listing.prefix }),
        drop: (src, destPrefix, mode) => void this.copy.into(destPrefix, src, mode),
      }),
      onContentChanged((accountId, container) => {
        if (accountId === props.accountId && container === props.container) listing.refreshSoon(CHANGE_REFRESH_MS);
      }),
    ];
    void this.fileDrag.listen(); // stops itself when disposed meanwhile
  }

  dispose() {
    for (const f of this.#disconnect) f();
    this.rowDrag.dispose();
    this.fileDrag.dispose();
    this.listing.dispose();
  }
}
