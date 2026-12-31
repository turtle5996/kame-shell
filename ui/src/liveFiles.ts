import type { LiveFileItem } from "./types";

export const MAX_LIVE_FILE_BYTES = 15 * 1024 * 1024;
/** Larger pictures are only mentioned in a call, not shown. */
export const MAX_LIVE_IMAGE_BYTES = 4 * 1024 * 1024;
/** The server drops the call over a message of more than 1 MB, base64 and JSON included. */
const MAX_INLINE_BASE64 = 900 * 1024;
/** All of it stays in the context of the call, which is paid for. */
const MAX_NOTICE_CHARS = 20_000;

/** What the live models can look at as it is. */
const INLINE_IMAGES = new Set(["image/png", "image/jpeg", "image/webp"]);

type Named = Pick<LiveFileItem, "name" | "mime_type">;

export const isImageFile = ({ mime_type }: Named) => mime_type.startsWith("image/");
export const isMarkdownFile = ({ name, mime_type }: Named) =>
  /^text\/(x-)?markdown\b/.test(mime_type) || /\.(md|mdx|markdown)$/i.test(name);
export const isTextFile = (file: Named) =>
  isMarkdownFile(file) ||
  file.mime_type.startsWith("text/") ||
  /^application\/(json|xml|yaml|x-yaml|toml|javascript)\b/.test(file.mime_type);

/** Browsers do not know the type of every file, Markdown among them. */
export const mimeOf = (file: File): string =>
  file.type || (/\.(md|mdx|markdown)$/i.test(file.name) ? "text/markdown" : "application/octet-stream");

/** Tells the AI of a call about a file, with its text if there is any. */
export function liveFileNotice(file: LiveFileItem, text?: string | null): string {
  const head = `[라이브 보관함 파일 공유] ${file.name} (id: ${file.id}, ${file.mime_type}, ${file.size_bytes} bytes)`;
  const body = (text ?? file.preview ?? "").trim();
  if (!body) return head;
  return `${head}\n\n${body.length > MAX_NOTICE_CHARS ? `${body.slice(0, MAX_NOTICE_CHARS)}\n…(이하 생략)` : body}`;
}

export interface LiveImage {
  imageBase64: string;
  mimeType: string;
}

const base64Of = (url: string) => url.slice(url.indexOf(",") + 1);

const readBase64 = (blob: Blob) =>
  new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(base64Of(reader.result as string));
    reader.onerror = () => reject(new Error("이미지를 읽지 못했습니다."));
    reader.readAsDataURL(blob);
  });

/** A picture as a call can take it, made smaller if needed; null if it cannot be shown. */
export async function toLiveImage(blob: Blob, mimeType: string): Promise<LiveImage | null> {
  if (blob.size > MAX_LIVE_IMAGE_BYTES) return null;
  if (INLINE_IMAGES.has(mimeType) && (blob.size * 4) / 3 <= MAX_INLINE_BASE64) {
    return { imageBase64: await readBase64(blob), mimeType };
  }
  const url = URL.createObjectURL(blob);
  try {
    const image = new Image();
    image.src = url;
    await image.decode();
    const canvas = document.createElement("canvas");
    for (const side of [1600, 1100, 700]) {
      const scale = Math.min(1, side / Math.max(image.naturalWidth, image.naturalHeight));
      canvas.width = Math.max(1, Math.round(image.naturalWidth * scale));
      canvas.height = Math.max(1, Math.round(image.naturalHeight * scale));
      const context = canvas.getContext("2d")!;
      // JPEG has no transparency, which would turn black.
      context.fillStyle = "#fff";
      context.fillRect(0, 0, canvas.width, canvas.height);
      context.drawImage(image, 0, 0, canvas.width, canvas.height);
      const imageBase64 = base64Of(canvas.toDataURL("image/jpeg", 0.82));
      if (imageBase64 && imageBase64.length <= MAX_INLINE_BASE64) return { imageBase64, mimeType: "image/jpeg" };
    }
    return null;
  } catch {
    // A format this WebView cannot draw.
    return null;
  } finally {
    URL.revokeObjectURL(url);
  }
}
