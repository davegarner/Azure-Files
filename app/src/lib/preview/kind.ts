import type { BlobEntry } from "$lib/api";

export type PreviewKind = "image" | "pdf" | "text" | "none";

const IMAGE = new Set(["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "svg", "avif", "heic", "heif", "tif", "tiff"]);
const BINARY = new Set(
  ("zip gz tgz bz2 xz 7z rar tar iso dmg pkg exe msi dll so dylib bin dat class jar " +
    "doc docx xls xlsx ppt pptx odt ods odp pages numbers key " +
    "mp3 m4a wav flac aac ogg mp4 mov m4v avi mkv webm " +
    "parquet avro orc sqlite db mdb bak vhd vhdx psd ai ttf otf woff woff2").split(" "),
);

/** How to preview a file, by its extension. Unknown kinds are tried as text. */
export function previewKind(b: BlobEntry): PreviewKind {
  const leaf = b.name.slice(b.name.lastIndexOf("/") + 1);
  const dot = leaf.lastIndexOf(".");
  const ext = dot >= 0 ? leaf.slice(dot + 1).toLowerCase() : "";
  if (IMAGE.has(ext)) return "image";
  if (ext === "pdf") return "pdf";
  if (BINARY.has(ext)) return "none";
  const type = b.contentType ?? "";
  if (ext === "" && type.startsWith("image/")) return "image";
  if (ext === "" && type === "application/pdf") return "pdf";
  return "text";
}

/** Type for the browser engine; SVG needs it, the others are recognised anyway. */
export const imageType = (name: string) => (name.toLowerCase().endsWith(".svg") ? "image/svg+xml" : "");

/** File content as text; null when it isn't text. */
export function decodeText(data: ArrayBuffer): string | null {
  const bytes = new Uint8Array(data);
  if (bytes[0] === 0xff && bytes[1] === 0xfe) return new TextDecoder("utf-16le").decode(bytes);
  if (bytes[0] === 0xfe && bytes[1] === 0xff) return new TextDecoder("utf-16be").decode(bytes);
  if (bytes.subarray(0, 8192).includes(0)) return null;
  return new TextDecoder().decode(bytes);
}
