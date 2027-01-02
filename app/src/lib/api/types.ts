// The data exchanged with the Rust commands (app/src-tauri/src/commands).

export type AuthType = "connection_string" | "entra" | "access_key" | "none";
/** Kind of storage behind an account. */
export type Provider = "azure_blob" | "s3" | "onedrive" | "sharepoint" | "local";

export interface Account {
  id: string;
  displayName: string;
  provider: Provider;
  accountName: string;
  authType: AuthType;
  tenantId: string | null;
  clientId: string | null;
}

/** A SharePoint site. */
export interface Site {
  id: string;
  displayName: string | null;
  webUrl: string | null;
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

/** Abilities only some accounts have. */
export interface Features {
  /** Null: no share links; `noLinksReason` may say why. */
  shareLinks: LinkRules | null;
  noLinksReason: string | null;
  /** Access tiers a file can be moved to; empty when it can't. */
  tiers: string[];
  versions: boolean;
  /** Headers, metadata and tags can be edited; null = they can't. */
  details: DetailRules | null;
}

export interface DetailRules {
  /** What else happens when a file is edited. */
  hint: string;
}

export interface Headers {
  contentType: string | null;
  contentEncoding: string | null;
  contentLanguage: string | null;
  contentDisposition: string | null;
  cacheControl: string | null;
}

/** What of a file can be edited. */
export interface Details {
  headers: Headers;
  metadata: Record<string, string>;
  /** Null when they can't be read; `noTagsReason` says why. */
  tags: Record<string, string> | null;
  noTagsReason: string | null;
}

/** What it leaves out stays. */
export interface DetailsChange {
  /** Empty = remove. */
  headers: Partial<Headers>;
  /** Null = remove. */
  metadata: Record<string, string | null>;
  tags: Record<string, string | null>;
}

export interface LinkRules {
  /** Longest life of a link; null = no limit. */
  maxDays: number | null;
  /** Folders can be shared too. */
  folders: boolean;
  /** Links can be limited to people of the same organisation. */
  organization: boolean;
  /** How to end a link before it expires. */
  cancelHint: string;
}

export interface ShareLink {
  url: string;
  /** When it really ends; null = never. */
  expiresMs: number | null;
}

/** One kept version of a file. */
export interface FileVersion {
  id: string;
  current: boolean;
  /** An Azure snapshot. */
  snapshot: boolean;
  lastModifiedMs: number | null;
  size: number | null;
  accessTier: string | null;
  modifiedBy: string | null;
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

export interface SearchPage {
  matches: BlobEntry[];
  /** Names looked at in this step. */
  scanned: number;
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

/** What can be queued with `startTransfers`. */
export type TransferKind = "upload" | "download";
export type ConflictChoice = "overwrite" | "skip" | "cancel";
export type TransferStatus = "queued" | "running" | "paused" | "completed" | "failed" | "cancelled";

/** One planned file transfer. `exists` = destination already present. */
export interface TransferItem {
  blobName: string;
  localPath: string;
  size: number;
  exists: boolean;
}

/** One file to copy to another account. */
export interface BetweenItem {
  from: string;
  to: string;
  size: number;
  exists: boolean;
}

export interface TransferInfo {
  id: number;
  /** "copy" = from another account (`source`). */
  kind: TransferKind | "copy";
  accountId: string;
  container: string;
  blobName: string;
  /** Empty for copies. */
  localPath: string;
  /** Set when an earlier version is downloaded. */
  version: string | null;
  /** Set for copies; `remove` = the original is deleted afterwards (a move). */
  source: { accountId: string; container: string; blobName: string; remove: boolean } | null;
  total: number;
  done: number;
  status: TransferStatus;
  error: string | null;
  /** Running, but the connection was lost: trying again shortly. */
  waiting: boolean;
  /** `retryTransfer` goes on where it stopped instead of starting over. */
  resumable: boolean;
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
  /** Set while an archived file is on its way back, e.g. "rehydrate-pending-to-hot". */
  archiveStatus: string | null;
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
  /** Look for a newer version of the app by itself. */
  checkUpdates: boolean;
  /** Bytes per second for all uploads together; null = no limit. */
  uploadLimit: number | null;
  downloadLimit: number | null;
  /** Say when a longer batch of transfers is over. */
  notifyWhenDone: boolean;
}

/**
 * `missing`: not in the destination; `newer`: same size, but changed later than there; `extra`: only there.
 * `conflict`, only in a sync plan: other size, and it was changed there last (or nobody can tell).
 */
export type DifferenceKind = "missing" | "size" | "newer" | "conflict" | "extra";

export interface Difference {
  kind: DifferenceKind;
  /** Name below the folder it was found in. */
  path: string;
  /** Name below the destination folder a copy belongs under. */
  to: string;
  source: { size: number; lastModifiedMs: number | null } | null;
  dest: { size: number; lastModifiedMs: number | null } | null;
}

export interface Comparison {
  /** By kind, then by name. */
  differences: Difference[];
  /** Files that seem to be the same. */
  same: number;
}

/** "up": from this computer to the account. */
export type SyncDirection = "up" | "down";

export interface SyncStep extends Difference {
  /** The transfer that settles it; null for `extra`. */
  item: TransferItem | null;
}

export interface SyncPlan {
  /** By kind, then by name. */
  steps: SyncStep[];
  /** Files that seem to be the same. */
  same: number;
  /** Files that can't be part of it. */
  skipped: { path: string; reason: string }[];
}

export interface Total {
  files: number;
  bytes: number;
}

/** Totals by name, largest first; `more` smaller ones are only in `rest`. */
export interface UsageGroups {
  /** The name is empty for files that have none (no subfolder, extension or tier). */
  list: (Total & { name: string })[];
  more: number;
  rest: Total;
}

/** What takes up the space below a folder. */
export interface Usage {
  total: Total;
  /** Folders directly below it. */
  folders: UsageGroups;
  /** Extensions, without the dot. */
  types: UsageGroups;
  tiers: UsageGroups;
  /** Full names, largest first. */
  largest: { name: string; size: number; lastModifiedMs: number | null }[];
  /** False when stopped: only what was counted until then. */
  complete: boolean;
}

/** A newer version of the app. */
export interface UpdateInfo {
  version: string;
  /** Plain text. */
  notes: string | null;
}
