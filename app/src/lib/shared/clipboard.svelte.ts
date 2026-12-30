// In-app clipboard for Copy / Cut / Paste of blobs and folders. Lives at
// module level so it survives switching containers.

export interface Clip {
  mode: "copy" | "move";
  accountId: string;
  container: string;
  /** Full blob names. */
  blobs: string[];
  /** Sizes of `blobs`, in the same order. */
  sizes: number[];
  /** Full folder prefixes ending in "/". */
  folders: string[];
}

export const clipboard = $state<{ clip: Clip | null }>({ clip: null });
