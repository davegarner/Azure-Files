// Typed wrappers around the Rust commands in src-tauri/src/state.rs.
import { invoke } from "@tauri-apps/api/core";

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
};
