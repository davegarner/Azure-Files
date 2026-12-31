// This computer, shown as an account that is always there. Its files can be
// looked at, opened and copied to and from other accounts, not changed.
import type { BlobEntry, PasteMode } from "$lib/api";

/** Id of the built-in account (`LOCAL_ACCOUNT_ID` in the core). */
export const LOCAL_ACCOUNT = "local";

export const isLocal = (accountId: string | null | undefined): boolean => accountId === LOCAL_ACCOUNT;

export const NOT_YET = "Not available for files on this computer yet";

/** Why files can't be copied or moved from one account to another; empty when they can. */
export function localBlock(from: string, to: string, mode: PasteMode): string {
  if (isLocal(from) && isLocal(to)) return "Files can't be copied or moved within this computer yet.";
  if (mode === "move" && (isLocal(from) || isLocal(to))) return "Files can't be moved to or from this computer yet, only copied.";
  return "";
}

/** Its content is only in iCloud, OneDrive etc.: reading it makes the system download it. */
export const isOnlineOnly = (b: BlobEntry): boolean => b.accessTier === "Online only";
