// Typed wrappers around the Rust commands in src-tauri/src/state.rs.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type AuthType = "connection_string" | "entra";

export interface Account {
  id: string;
  displayName: string;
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
}

export interface ListPage {
  /** Full prefixes ending in "/", e.g. "photos/2024/". */
  folders: string[];
  blobs: BlobEntry[];
  nextMarker: string | null;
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
  signIn: (accountId: string) => invoke<void>("sign_in", { accountId }),
  removeAccount: (accountId: string) => invoke<void>("remove_account", { accountId }),
  listContainers: (accountId: string) => invoke<string[]>("list_containers", { accountId }),
  listFolder: (accountId: string, container: string, prefix: string, marker: string | null) =>
    invoke<ListPage>("list_folder", { accountId, container, prefix, marker }),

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
