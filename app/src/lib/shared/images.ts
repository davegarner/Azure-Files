import type { BlobEntry } from "$lib/api";
import { extensionOf } from "./paths";

const IMAGE = new Set(["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "svg", "avif", "heic", "heif", "tif", "tiff"]);

/** By its extension, or without one by its type. */
export function isImage(b: Pick<BlobEntry, "name" | "contentType">): boolean {
  const ext = extensionOf(b.name);
  return ext === "" ? (b.contentType ?? "").startsWith("image/") : IMAGE.has(ext);
}

/** Type for the browser engine; SVG needs it, the others are recognised anyway. */
export const imageType = (name: string) => (extensionOf(name) === "svg" ? "image/svg+xml" : "");
