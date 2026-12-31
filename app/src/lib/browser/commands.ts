import type { PasteMode } from "$lib/api";
import { clipboard } from "$lib/shared/clipboard.svelte";
import type { Command, CommandId, Commands } from "$lib/shared/commands";
import { isLocal, NOT_YET } from "$lib/shared/local";
import { isMac } from "$lib/shared/platform";
import type { Browser } from "./browser.svelte";

/** " (3)" after a label; nothing for one item. */
const counted = (label: string, count: number) => (count > 1 ? `${label} (${count})` : label);

/** What can be done in this browser now: the button bar, menus and keys all go by this. */
export function browserCommands(b: Browser): Commands {
  const { listing } = b;
  const navigation: Commands = {
    up: { enabled: true, run: () => void (b.up() || b.props.onback()), reason: "" },
    refresh: { enabled: !listing.loading, run: listing.refresh },
  };
  const commands = { ...navigation, ...(listing.showDeleted ? deletedCommands(b) : liveCommands(b)) };
  if (isLocal(b.props.accountId)) {
    for (const id of NOT_LOCAL) commands[id] = { enabled: false, run: () => {}, reason: NOT_YET };
  }
  return commands;
}

/** What can't be done with files of this computer. */
const NOT_LOCAL: CommandId[] = [
  "newFolder", "upload", "uploadFolder", "download", "sync", "cut", "duplicate", "rename", "delete", "moveToPane",
];

function deletedCommands({ status, selection, edit }: Browser): Commands {
  const restorable = selection.deletedCount + selection.folders.size;
  const nothing = restorable > 0 ? "" : "Select deleted items first";
  return {
    restore: {
      enabled: !status.working && restorable > 0,
      run: () => void edit.bulk("restore"),
      label: counted("Restore", restorable),
      reason: nothing,
    },
    purge: {
      enabled: !status.working && !edit.purgeBlockedReason && restorable > 0,
      run: () => (edit.confirm = "purge"),
      reason: edit.purgeBlockedReason || nothing,
    },
  };
}

function liveCommands({ status, listing, selection, edit, copy, transfer, open, extras }: Browser): Commands {
  const { busy, working } = status;
  const { count, canCopy, single, isOneFile } = selection;
  const clip = clipboard.clip;
  const clipCount = clip ? clip.blobs.length + clip.folders.length : 0;
  const nothing = count === 0 ? "Select files or folders first" : "";
  // Search results come from many folders, so nothing can be put "here".
  const inFolder = !listing.results;
  const searching = inFolder ? "" : "Close the search first";
  const notSingle = single ? "" : "Select one file or folder";
  const usageFolder = single?.endsWith("/") ? single : inFolder ? listing.prefix : null;
  const features = extras.features;
  const links = features?.shareLinks ?? null;
  const canShare = links !== null && single !== null && (links.folders || !single.endsWith("/"));
  const toPane = (mode: PasteMode): Command => ({
    enabled: canCopy && !busy,
    run: () => copy.toNextPane(mode),
    reason: nothing,
  });
  return {
    newFolder: { enabled: !busy && inFolder, run: () => (edit.prompt = "newFolder"), reason: searching },
    upload: { enabled: !busy && inFolder, run: transfer.pickFiles, reason: searching },
    uploadFolder: { enabled: !busy && inFolder, run: transfer.pickFolder, reason: searching },
    download: { enabled: !busy && count > 0, run: transfer.downloadSelected, label: counted("Download", count), reason: nothing },
    cut: { enabled: canCopy, run: () => copy.toClipboard("move"), reason: nothing },
    copy: { enabled: canCopy, run: () => copy.toClipboard("copy"), reason: nothing },
    paste: {
      enabled: !busy && clip !== null && copy.blockedReason === "",
      run: () => void copy.paste(),
      label: counted(clip?.mode === "move" ? "Move Here" : "Paste", clipCount),
      reason: copy.blockedReason,
    },
    duplicate: { enabled: canCopy && !busy && inFolder, run: copy.duplicate, reason: searching || nothing },
    ...(isMac ? { view: { enabled: isOneFile, run: open.quickLook, reason: isOneFile ? "" : "Select one file" } } : {}),
    open: { enabled: selection.canOpen, run: open.selected, reason: nothing },
    rename: {
      enabled: !busy && (single !== null || canCopy),
      run: () => (edit.prompt = single === null ? "renameMany" : "rename"),
      label: counted("Rename", count),
      reason: nothing,
    },
    properties: { enabled: edit.canShowProperties, run: edit.showProperties, reason: notSingle },
    share: {
      enabled: canShare,
      run: () => (extras.sharing = single),
      reason: canShare ? "" : (features?.noLinksReason ?? (links?.folders ? notSingle : "Select one file")),
    },
    ...(features?.tiers.length
      ? { tier: { enabled: canCopy && !working, run: () => (extras.choosingTier = true), reason: nothing } }
      : {}),
    ...(features?.details
      ? { details: { enabled: canCopy && !working, run: extras.editDetails, reason: nothing } }
      : {}),
    ...(features?.versions
      ? { versions: { enabled: isOneFile, run: () => (extras.versionsOf = single), reason: isOneFile ? "" : "Select one file" } }
      : {}),
    delete: {
      enabled: !working && count > 0,
      run: () => (edit.confirm = "delete"),
      label: counted("Delete", count),
      reason: nothing,
    },
    copyToPane: toPane("copy"),
    moveToPane: toPane("move"),
    usage: { enabled: usageFolder !== null, run: () => (extras.usageOf = usageFolder), reason: searching },
    sync: { enabled: !busy && inFolder, run: () => (extras.syncing = true), reason: searching },
    compare: { enabled: !busy && inFolder, run: copy.compareWithNextPane, reason: searching },
  };
}
