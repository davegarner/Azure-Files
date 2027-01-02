// Typed wrappers around the Rust commands (app/src-tauri/src/commands) and events.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  Account,
  BetweenItem,
  BlobEntry,
  BlobProperties,
  BulkActionKind,
  BulkResult,
  ChangedFile,
  CommandError,
  Comparison,
  DeletePolicy,
  Details,
  DetailsChange,
  DragOutResult,
  Features,
  FileVersion,
  FolderStats,
  ListPage,
  OpenResult,
  PasteMode,
  RenameItem,
  SaveBackResult,
  SearchPage,
  Settings,
  ShareLink,
  SyncDirection,
  SyncPlan,
  Total,
  TransferInfo,
  TransferItem,
  TransferKind,
  UpdateInfo,
  Usage,
  Site,
} from "./types";

export type * from "./types";

/** Normalise anything thrown by invoke() into a CommandError. */
export function toError(e: unknown): CommandError {
  if (e && typeof e === "object" && "code" in e && "message" in e) {
    return e as CommandError;
  }
  return { code: "internal", message: String(e) };
}

interface FolderRef {
  accountId: string;
  container: string;
  prefix: string;
}

export const api = {
  listAccounts: () => invoke<Account[]>("list_accounts"),
  addConnectionStringAccount: (displayName: string, connectionString: string) =>
    invoke<Account>("add_connection_string_account", { displayName, connectionString }),
  addEntraAccount: (displayName: string, accountName: string, tenantId: string, clientId: string) =>
    invoke<Account>("add_entra_account", { displayName, accountName, tenantId, clientId }),
  /** `endpoint` = an S3-compatible service; `bucket` = show only that bucket. */
  addS3Account: (
    displayName: string,
    accessKeyId: string,
    secretAccessKey: string,
    region: string,
    endpoint: string | null,
    bucket: string | null,
  ) => invoke<Account>("add_s3_account", { displayName, accessKeyId, secretAccessKey, region, endpoint, bucket }),
  /** Blank IDs use the app's own registration; a blank name is filled in. */
  addOneDriveAccount: (displayName: string, tenantId: string, clientId: string) =>
    invoke<Account>("add_onedrive_account", { displayName, tenantId, clientId }),
  /** Sign in to SharePoint, or go on with the sign-in of account `reuse`. Returns the sites the user follows. */
  openSharePoint: (tenantId: string, clientId: string, reuse: string | null) =>
    invoke<Site[]>("open_sharepoint", { tenantId, clientId, reuse }),
  /** By words or web address; after `openSharePoint`. */
  findSharePointSites: (query: string) => invoke<Site[]>("find_sharepoint_sites", { query }),
  addSharePointAccount: (displayName: string, site: Site) =>
    invoke<Account>("add_sharepoint_account", { displayName, site }),
  /** Stop waiting for the browser while adding an account. */
  cancelSignIn: () => invoke<void>("cancel_sign_in"),
  adminApprovalLink: (sharepoint: boolean) => invoke<string>("admin_approval_link", { sharepoint }),
  signIn: (accountId: string) => invoke<void>("sign_in", { accountId }),
  removeAccount: (accountId: string) => invoke<void>("remove_account", { accountId }),
  listContainers: (accountId: string) => invoke<string[]>("list_containers", { accountId }),
  listFolder: (accountId: string, container: string, prefix: string, marker: string | null, includeDeleted = false) =>
    invoke<ListPage>("list_folder", { accountId, container, prefix, marker, includeDeleted }),
  folderStats: (accountId: string, container: string, prefix: string) =>
    invoke<FolderStats>("folder_stats", { accountId, container, prefix }),
  /** One step of a search under `prefix`; go on with `nextMarker` until it is null. */
  searchPage: (accountId: string, container: string, prefix: string, query: string, marker: string | null) =>
    invoke<SearchPage>("search_page", { accountId, container, prefix, query, marker }),
  /** The first `maxBytes` of a file. */
  readBlobStart: (accountId: string, container: string, name: string, maxBytes: number) =>
    invoke<ArrayBuffer>("read_blob_start", { accountId, container, name, maxBytes }),
  getDeletePolicy: (accountId: string) => invoke<DeletePolicy>("get_delete_policy", { accountId }),
  bulkAction: (accountId: string, container: string, action: BulkActionKind, blobs: string[], folders: string[]) =>
    invoke<BulkResult>("bulk_action", { accountId, container, action, blobs, folders }),
  planRename: (accountId: string, container: string, from: string, newName: string) =>
    invoke<RenameItem[]>("plan_rename", { accountId, container, from, newName }),
  runRenames: (accountId: string, container: string, items: RenameItem[]) =>
    invoke<BulkResult>("run_renames", { accountId, container, items }),
  /** Rename many items, or none if a new name is taken (rejects). */
  renameMany: (accountId: string, container: string, names: { from: string; name: string }[]) =>
    invoke<BulkResult>("rename_many", { accountId, container, names }),
  planPaste: (
    accountId: string,
    srcContainer: string,
    blobs: string[],
    folders: string[],
    destContainer: string,
    destPrefix: string,
    mode: PasteMode,
  ) => invoke<RenameItem[]>("plan_paste", { accountId, srcContainer, blobs, folders, destContainer, destPrefix, mode }),
  runPaste: (
    accountId: string,
    srcContainer: string,
    destContainer: string,
    items: RenameItem[],
    folders: string[],
    mode: PasteMode,
  ) => invoke<BulkResult>("run_paste", { accountId, srcContainer, destContainer, items, folders, mode }),
  /** Plan copying items of one account into `destPrefix` of another. */
  planBetweenAccounts: (
    src: { accountId: string; container: string; blobs: string[]; sizes: number[]; folders: string[] },
    destAccountId: string,
    destContainer: string,
    destPrefix: string,
  ) =>
    invoke<BetweenItem[]>("plan_between_accounts", {
      srcAccountId: src.accountId,
      srcContainer: src.container,
      blobNames: src.blobs,
      blobSizes: src.sizes,
      folders: src.folders,
      destAccountId,
      destContainer,
      destPrefix,
    }),
  /** Queue planned copies; they show in the transfer panel. */
  startBetweenAccounts: (
    src: { accountId: string; container: string },
    destAccountId: string,
    destContainer: string,
    items: BetweenItem[],
    mode: PasteMode,
  ) =>
    invoke<number[]>("start_between_accounts", {
      srcAccountId: src.accountId,
      srcContainer: src.container,
      destAccountId,
      destContainer,
      items,
      mode,
    }),
  /** What `source` has that `dest` lacks and the other way round; null when stopped. */
  compareFolders: (source: FolderRef, dest: FolderRef) => invoke<Comparison | null>("compare_folders", { source, dest }),
  stopCompare: () => invoke<void>("stop_compare"),
  /** Files found so far. */
  onCompareProgress: (cb: (found: number) => void): Promise<UnlistenFn> =>
    listen<number>("compare-progress", (e) => cb(e.payload)),
  /** What a one-way sync of a local folder and `folder` would transfer; null when stopped. Changes nothing. */
  planSync: (localDir: string, folder: FolderRef, direction: SyncDirection) =>
    invoke<SyncPlan | null>("plan_sync", { localDir, folder, direction }),
  stopSync: () => invoke<void>("stop_sync"),
  /** Files found so far. */
  onSyncProgress: (cb: (found: number) => void): Promise<UnlistenFn> => listen<number>("sync-progress", (e) => cb(e.payload)),
  /** What takes up the space below `prefix`; one at a time. */
  folderUsage: (accountId: string, container: string, prefix: string) =>
    invoke<Usage>("folder_usage", { accountId, container, prefix }),
  /** End it early: it then gives what it has counted. */
  stopUsage: () => invoke<void>("stop_usage"),
  onUsageProgress: (cb: (soFar: Total) => void): Promise<UnlistenFn> => listen<Total>("usage-progress", (e) => cb(e.payload)),
  createFolder: (accountId: string, container: string, parent: string, name: string) =>
    invoke<string>("create_folder", { accountId, container, parent, name }),
  createContainer: (accountId: string, name: string) => invoke<void>("create_container", { accountId, name }),
  deleteContainer: (accountId: string, name: string) => invoke<void>("delete_container", { accountId, name }),
  getBlobProperties: (accountId: string, container: string, name: string) =>
    invoke<BlobProperties>("get_blob_properties", { accountId, container, name }),
  getFeatures: (accountId: string) => invoke<Features>("get_features", { accountId }),
  /** A read-only link to `name` (a folder if it ends in "/") that lasts `lifetimeSecs`. */
  shareLink: (accountId: string, container: string, name: string, lifetimeSecs: number, organization: boolean) =>
    invoke<ShareLink>("share_link", { accountId, container, name, lifetimeSecs, organization }),
  setTier: (accountId: string, container: string, blobs: string[], folders: string[], tier: string) =>
    invoke<BulkResult>("set_tier", { accountId, container, blobs, folders, tier }),
  getDetails: (accountId: string, container: string, name: string) =>
    invoke<Details>("get_details", { accountId, container, name }),
  setDetails: (accountId: string, container: string, blobs: string[], folders: string[], change: DetailsChange) =>
    invoke<BulkResult>("set_details", { accountId, container, blobs, folders, change }),
  /** Newest first, the current one included. */
  listVersions: (accountId: string, container: string, name: string) =>
    invoke<FileVersion[]>("list_versions", { accountId, container, name }),
  restoreVersion: (accountId: string, container: string, name: string, version: string) =>
    invoke<void>("restore_version", { accountId, container, name, version }),
  /** Queue a download of an earlier version to `localPath`. */
  saveVersion: (accountId: string, container: string, name: string, version: string, size: number, localPath: string) =>
    invoke<number>("save_version", { accountId, container, name, version, size, localPath }),
  openBlob: (accountId: string, container: string, blob: BlobEntry, withApp: string | null = null) =>
    invoke<OpenResult>("open_blob", {
      accountId,
      container,
      blobName: blob.name,
      size: blob.size,
      lastModifiedMs: blob.lastModifiedMs,
      withApp,
    }),
  quickLookBlob: (accountId: string, container: string, blob: BlobEntry) =>
    invoke<OpenResult>("quick_look_blob", {
      accountId,
      container,
      blobName: blob.name,
      size: blob.size,
      lastModifiedMs: blob.lastModifiedMs,
    }),
  dragOut: (accountId: string, container: string, blobs: BlobEntry[]) =>
    invoke<DragOutResult>("drag_out", {
      accountId,
      container,
      blobs: blobs.map((b) => ({ name: b.name, size: b.size, lastModifiedMs: b.lastModifiedMs })),
    }),
  onDragOutEnded: (cb: () => void): Promise<UnlistenFn> => listen("drag-out-ended", () => cb()),
  saveBack: (localPath: string, force: boolean) => invoke<SaveBackResult>("save_back", { localPath, force }),
  onOpenedFileChanged: (cb: (f: ChangedFile) => void): Promise<UnlistenFn> =>
    listen<ChangedFile>("opened-file-changed", (e) => cb(e.payload)),
  getSettings: () => invoke<Settings>("get_settings"),
  setCacheDir: (dir: string | null) => invoke<Settings>("set_cache_dir", { dir }),
  clearCache: () => invoke<Settings>("clear_cache"),
  setCheckUpdates: (on: boolean) => invoke<Settings>("set_check_updates", { on }),
  /** Bytes per second; null = no limit. */
  setSpeedLimits: (upload: number | null, download: number | null) =>
    invoke<Settings>("set_speed_limits", { upload, download }),
  setNotifyWhenDone: (on: boolean) => invoke<Settings>("set_notify_when_done", { on }),
  /** The newer version, or null. `automatic`: respects the user's setting. */
  checkForUpdate: (automatic: boolean) => invoke<UpdateInfo | null>("check_for_update", { automatic }),
  /** Downloads and installs what `checkForUpdate` found; the app restarts. */
  installUpdate: () => invoke<void>("install_update"),
  onUpdateProgress: (cb: (p: { done: number; total: number | null }) => void): Promise<UnlistenFn> =>
    listen<{ done: number; total: number | null }>("update-progress", (e) => cb(e.payload)),

  planUpload: (accountId: string, container: string, prefix: string, paths: string[]) =>
    invoke<TransferItem[]>("plan_upload", { accountId, container, prefix, paths }),
  planDownload: (
    accountId: string,
    container: string,
    currentPrefix: string,
    blobs: { name: string; size: number }[],
    folders: string[],
    destDir: string,
  ) =>
    invoke<TransferItem[]>("plan_download", {
      accountId,
      container,
      currentPrefix,
      blobNames: blobs.map((b) => b.name),
      blobSizes: blobs.map((b) => b.size),
      folders,
      destDir,
    }),
  startTransfers: (kind: TransferKind, accountId: string, container: string, items: TransferItem[]) =>
    invoke<number[]>("start_transfers", { kind, accountId, container, items }),
  cancelTransfer: (id: number) => invoke<void>("cancel_transfer", { id }),
  /** Stops it, keeping what is done so far; `retryTransfer` goes on. */
  pauseTransfer: (id: number) => invoke<void>("pause_transfer", { id }),
  resumeAllTransfers: () => invoke<void>("resume_all_transfers"),
  retryTransfer: (id: number) => invoke<void>("retry_transfer", { id }),
  clearFinished: () => invoke<void>("clear_finished"),
  listTransfers: () => invoke<TransferInfo[]>("list_transfers"),
  onTransferUpdate: (cb: (t: TransferInfo) => void): Promise<UnlistenFn> =>
    listen<TransferInfo>("transfer-update", (e) => cb(e.payload)),
};
