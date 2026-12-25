import { cubismCoreUrl } from "./characterStore";
import type { AvatarKind } from "./overlayProtocol";

export interface AvatarSnapshot {
  mimeType: string;
  /** Base64, without the data: prefix. */
  data: string;
}

export const SNAPSHOT_PX = 512;

/** On white, as a JPEG has no transparency. */
export function toJpeg(source: CanvasImageSource, width: number, height: number): AvatarSnapshot {
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const context = canvas.getContext("2d");
  if (!context) throw new Error("캐릭터 이미지를 만들지 못했습니다.");
  context.fillStyle = "#fff";
  context.fillRect(0, 0, width, height);
  context.drawImage(source, 0, 0, width, height);
  const url = canvas.toDataURL("image/jpeg", 0.9);
  return { mimeType: "image/jpeg", data: url.slice(url.indexOf(",") + 1) };
}

async function captureImageSnapshot(src: string): Promise<AvatarSnapshot> {
  const image = new Image();
  // Otherwise the canvas could not be read.
  image.crossOrigin = "anonymous";
  await new Promise<void>((resolve, reject) => {
    image.onload = () => resolve();
    image.onerror = () => reject(new Error("캐릭터 이미지를 불러오지 못했습니다."));
    image.src = src;
  });
  const { naturalWidth: w, naturalHeight: h } = image;
  const scale = Math.min(1, SNAPSHOT_PX / Math.max(w, h, 1));
  return toJpeg(image, Math.max(1, Math.round(w * scale)), Math.max(1, Math.round(h * scale)));
}

/** A picture of the character for the AI to look at. */
export async function captureAvatar(src: string, kind: AvatarKind): Promise<AvatarSnapshot> {
  if (kind === "image") return captureImageSnapshot(src);
  const { captureLive2DSnapshot } = await import("./components/Live2DCanvas");
  return captureLive2DSnapshot(src, cubismCoreUrl());
}
