// Commands the top button bar runs on the active pane. Each pane reports
// what it can do right now (the same rules as its right-click menu); a
// command the pane leaves out shows as a disabled button.

export type CommandId =
  | "up"
  | "refresh"
  | "newFolder"
  | "upload"
  | "uploadFolder"
  | "download"
  | "cut"
  | "copy"
  | "paste"
  | "duplicate"
  | "view"
  | "open"
  | "rename"
  | "properties"
  | "share"
  | "tier"
  | "details"
  | "versions"
  | "delete"
  | "restore"
  | "purge"
  | "copyToPane"
  | "moveToPane"
  | "compare"
  | "sync"
  | "usage";

export interface Command {
  enabled: boolean;
  run: () => void;
  /** Overrides the button's label, e.g. "Move Here" for a cut. */
  label?: string;
  /** Why it is disabled, shown as the tooltip. */
  reason?: string;
}

export type Commands = Partial<Record<CommandId, Command>>;
