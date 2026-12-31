// Small pictures of image files. The services have none to offer, so each
// image is read whole, once: a few at a time, big ones not at all.
import { api, type BlobEntry } from "$lib/api";
import { imageType, isImage } from "$lib/shared/images";
import { isOnlineOnly } from "$lib/shared/local";
import { extensionOf } from "$lib/shared/paths";
import { isMac } from "$lib/shared/platform";

/** Bigger images show an icon. */
export const MAX_BYTES = 10 * 1024 * 1024;
const AT_ONCE = 3;
/** Longest side, enough for a tile on a high-resolution screen. */
const EDGE = 280;
/** Thumbnails kept in memory, oldest use out first. */
const KEEP_BYTES = 50 * 1024 * 1024;

/** Can't be read without being brought back first. */
const ARCHIVED = new Set(["Archive", "GLACIER", "DEEP_ARCHIVE"]);
/** Only the engine on macOS shows these. */
const MAC_ONLY = new Set(["heic", "heif", "tif", "tiff"]);

export const hasThumbnail = (b: BlobEntry): boolean =>
  isImage(b) &&
  !b.deleted &&
  b.size > 0 &&
  b.size <= MAX_BYTES &&
  !ARCHIVED.has(b.accessTier ?? "") &&
  !isOnlineOnly(b) &&
  (isMac || !MAC_ONLY.has(extensionOf(b.name)));

/** Null: not an image the engine can show, so there is no point in reading it again. */
const kept = new Map<string, Blob | null>();
let keptBytes = 0;

function keep(key: string, picture: Blob | null) {
  forget(key);
  kept.set(key, picture);
  keptBytes += picture?.size ?? 0;
  for (const oldest of kept.keys()) {
    if (keptBytes <= KEEP_BYTES) break;
    forget(oldest);
  }
}

function forget(key: string) {
  keptBytes -= kept.get(key)?.size ?? 0;
  kept.delete(key);
}

let running = 0;
const waiting: (() => void)[] = [];

/**
 * The thumbnail of an image, or null when it has none. Aborting `signal`
 * drops a request that is still waiting its turn. Rejects when the file
 * can't be read.
 */
export async function thumbnail(accountId: string, container: string, b: BlobEntry, signal: AbortSignal): Promise<Blob | null> {
  const key = JSON.stringify([accountId, container, b.name, b.size, b.lastModifiedMs]);
  const known = () => {
    const picture = kept.get(key);
    if (picture !== undefined) keep(key, picture); // most recently used
    return picture;
  };
  const already = known();
  if (already !== undefined) return already;
  if (running >= AT_ONCE) await new Promise<void>((resolve) => waiting.push(resolve));
  running++;
  try {
    if (signal.aborted) return null;
    // Another pane may have asked for it meanwhile.
    const meanwhile = known();
    if (meanwhile !== undefined) return meanwhile;
    const data = await api.readBlobStart(accountId, container, b.name, MAX_BYTES);
    const picture = await shrink(new Blob([data], { type: imageType(b.name) }), b.name).catch(() => null);
    keep(key, picture);
    return picture;
  } finally {
    running--;
    waiting.shift()?.();
  }
}

async function shrink(file: Blob, name: string): Promise<Blob> {
  const url = URL.createObjectURL(file);
  try {
    const img = new Image();
    img.src = url;
    await img.decode();
    const [w, h] = [img.naturalWidth, img.naturalHeight];
    const scale = EDGE / Math.max(w, h);
    // Drawings scale by themselves, and small pictures need no other copy.
    if (file.type === "image/svg+xml" || (scale >= 1 && file.size < 100_000)) return file;
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(w * Math.min(scale, 1)));
    canvas.height = Math.max(1, Math.round(h * Math.min(scale, 1)));
    canvas.getContext("2d")!.drawImage(img, 0, 0, canvas.width, canvas.height);
    const photo = ["jpg", "jpeg", "heic", "heif"].includes(extensionOf(name)); // others can be see-through
    return await new Promise<Blob>((resolve, reject) =>
      canvas.toBlob((b) => (b ? resolve(b) : reject(new Error("no picture"))), photo ? "image/jpeg" : "image/png", 0.8),
    );
  } finally {
    URL.revokeObjectURL(url);
  }
}
