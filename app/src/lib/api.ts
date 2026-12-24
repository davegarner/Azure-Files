// Typed wrappers around the Rust commands in src-tauri/src/state.rs.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type AuthType = "connection_string" | "entra" | "access_key";
/** Kind of storage behind an account. */
export type Provider = "azure_blob" | "s3" | "onedrive" | "sharepoint";

export interface Account {
  id: string;
  displayName: string;
  provider: Provider;
  accountName: string;
  authType: AuthType;
  tenantId: string | null;
  clientId: string | null;
}

export type ErrorCode = "invalid_input" | "sign_in_required" | "storage" | "internal";

export interface CommandError {
  code: ErrorCode;
  message: string;
}

export interface BlobEntry {
  /** Full blob name, e.g. "photos/2024/a.jpg". */
  name: string;
  size: number;
  lastModifiedMs: number | null;
  contentType: string | null;
  accessTier: string | null;
  /** Soft-deleted (only returned when listing with includeDeleted). */
  deleted: boolean;
  remainingRetentionDays: number | null;
  /** Hierarchical-namespace directory (shown for deleted folders). */
  isDirectory: boolean;
}

export interface DeletePolicy {
  /** False when the setting could not be read. */
  known: boolean;
  softDeleteEnabled: boolean;
  retentionDays: number | null;
  allowPermanentDelete: boolean;
  /** Deleted items go to the service's recycle bin (restored there, not here). */
  recycleBin: boolean;
}

export type BulkActionKind = "delete" | "restore" | "purge";
export type PasteMode = "copy" | "move";

/** One blob to move by a rename; `exists` = destination already present. */
export interface RenameItem {
  from: string;
  to: string;
  exists: boolean;
}

export interface BulkResult {
  succeeded: number;
  failed: { name: string; error: string }[];
  purged: number;
  notPurgeable: string[];
}

export interface ListPage {
  /** Full prefixes ending in "/", e.g. "photos/2024/". */
  folders: string[];
  blobs: BlobEntry[];
  nextMarker: string | null;
}

/** Totals for everything under a folder (recursive). */
export interface FolderStats {
  files: number;
  bytes: number;
  lastModifiedMs: number | null;
  /** Counting stopped at the limit; files/bytes are lower bounds. */
  truncated: boolean;
}

export type TransferKind = "upload" | "download";
export type ConflictChoice = "overwrite" | "skip" | "cancel";
export type TransferStatus = "queued" | "running" | "completed" | "failed" | "cancelled";

/** One planned file transfer. `exists` = destination already present. */
export interface TransferItem {
  blobName: string;
  localPath: string;
  size: number;
  exists: boolean;
}

export interface TransferInfo {
  id: number;
  kind: TransferKind;
  accountId: string;
  container: string;
  blobName: string;
  localPath: string;
  total: number;
  done: number;
  status: TransferStatus;
  error: string | null;
}

/** System properties and metadata of one blob (Properties dialog). */
export interface BlobProperties {
  name: string;
  /** Without any query string, so never a SAS token. */
  url: string;
  size: number | null;
  contentType: string | null;
  contentEncoding: string | null;
  contentLanguage: string | null;
  contentDisposition: string | null;
  cacheControl: string | null;
  contentMd5: string | null;
  etag: string | null;
  createdMs: number | null;
  lastModifiedMs: number | null;
  blobType: string | null;
  accessTier: string | null;
  accessTierInferred: boolean | null;
  leaseState: string | null;
  leaseStatus: string | null;
  serverEncrypted: boolean | null;
  versionId: string | null;
  metadata: Record<string, string>;
}

export interface OpenResult {
  localPath: string;
  /** A download was queued; the file opens when it finishes. */
  downloading: boolean;
  /** Opened the local copy: it has edits not uploaded, though Azure has a newer version. */
  localChanges: boolean;
}

/** An opened file was saved (watcher event). */
export interface ChangedFile {
  localPath: string;
  accountId: string;
  container: string;
  blobName: string;
  size: number;
}

export interface SaveBackResult {
  queued: boolean;
  /** Not queued: the blob changed in Azure after it was opened (new last-modified). */
  remoteChangedMs: number | null;
}

export interface DragOutResult {
  started: boolean;
  /** Files being downloaded first; drag again when done. */
  downloading: number;
}

export interface Settings {
  /** Where opened files are cached now. */
  cacheRoot: string;
  /** Folder the user chose (cacheRoot is a subfolder of it), or null. */
  customCacheDir: string | null;
  defaultCacheDir: string;
  cacheBytes: number;
}

/** 1536 -> "1.5 KB". */
export function formatSize(n: number): string {
  if (n < 1024) return `${n} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let v = n / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(v < 10 ? 1 : 0)} ${units[i]}`;
}

/** Normalise anything thrown by invoke() into a CommandError. */
export function toError(e: unknown): CommandError {
  if (e && typeof e === "object" && "code" in e && "message" in e) {
    return e as CommandError;
  }
  return { code: "internal", message: String(e) };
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
  /** OneDrive, or with `siteUrl` the document libraries of a SharePoint site. */
  addGraphAccount: (displayName: string, tenantId: string, clientId: string, siteUrl: string | null) =>
    invoke<Account>("add_graph_account", { displayName, tenantId, clientId, siteUrl }),
  signIn: (accountId: string) => invoke<void>("sign_in", { accountId }),
  removeAccount: (accountId: string) => invoke<void>("remove_account", { accountId }),
  listContainers: (accountId: string) => invoke<string[]>("list_containers", { accountId }),
  listFolder: (accountId: string, container: string, prefix: string, marker: string | null, includeDeleted = false) =>
    invoke<ListPage>("list_folder", { accountId, container, prefix, marker, includeDeleted }),
  folderStats: (accountId: string, container: string, prefix: string) =>
    invoke<FolderStats>("folder_stats", { accountId, container, prefix }),
  getDeletePolicy: (accountId: string) => invoke<DeletePolicy>("get_delete_policy", { accountId }),
  bulkAction: (accountId: string, container: string, action: BulkActionKind, blobs: string[], folders: string[]) =>
    invoke<BulkResult>("bulk_action", { accountId, container, action, blobs, folders }),
  planRename: (accountId: string, container: string, from: string, newName: string) =>
    invoke<RenameItem[]>("plan_rename", { accountId, container, from, newName }),
  runRenames: (accountId: string, container: string, items: RenameItem[]) =>
    invoke<BulkResult>("run_renames", { accountId, container, items }),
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
  createFolder: (accountId: string, container: string, parent: string, name: string) =>
    invoke<string>("create_folder", { accountId, container, parent, name }),
  createContainer: (accountId: string, name: string) => invoke<void>("create_container", { accountId, name }),
  deleteContainer: (accountId: string, name: string) => invoke<void>("delete_container", { accountId, name }),
  getBlobProperties: (accountId: string, container: string, name: string) =>
    invoke<BlobProperties>("get_blob_properties", { accountId, container, name }),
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
  retryTransfer: (id: number) => invoke<void>("retry_transfer", { id }),
  clearFinished: () => invoke<void>("clear_finished"),
  listTransfers: () => invoke<TransferInfo[]>("list_transfers"),
  onTransferUpdate: (cb: (t: TransferInfo) => void): Promise<UnlistenFn> =>
    listen<TransferInfo>("transfer-update", (e) => cb(e.payload)),
};
