import { invoke, isTauri } from "@tauri-apps/api/core";
import { joinPath } from "./paths";
import type { Node } from "./types";

/** What this machine calls its file manager. */
export const FILE_MANAGER = /Windows/.test(globalThis.navigator?.userAgent ?? "")
  ? "탐색기"
  : /Linux/.test(globalThis.navigator?.userAgent ?? "")
    ? "파일 관리자"
    : "Finder";

/** Only the desktop shell can open it. */
export const isDesktopFinderAvailable = (): boolean => isTauri();

/** Selects a file, or opens a folder, of this machine. */
export async function revealInFinder(absPath: string): Promise<void> {
  try {
    await invoke<void>("reveal_in_finder", { path: absPath });
  } catch (error) {
    throw new Error(String(error));
  }
}

/**
 * Downloads a URL to this computer's Downloads folder on desktop (returning the
 * saved absolute path), or triggers a browser download on the web (returning null).
 */
export async function downloadFile(url: string, filename: string): Promise<string | null> {
  if (!url) throw new Error("다운로드 주소가 없습니다.");
  if (isTauri()) {
    // The shell cannot reach what only lives in this page.
    if (url.startsWith("blob:")) return saveBlob(await (await fetch(url)).blob(), filename);
    try {
      return await invoke<string>("save_download", { url, filename });
    } catch (error) {
      throw new Error(String(error));
    }
  }
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  a.rel = "noopener";
  document.body.appendChild(a);
  a.click();
  a.remove();
  return null;
}

/** Like `downloadFile`, for data that is already here. */
export async function saveBlob(blob: Blob, filename: string): Promise<string | null> {
  if (isTauri()) {
    const dataUrl = await new Promise<string>((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => resolve(String(reader.result));
      reader.onerror = () => reject(new Error("파일을 읽지 못했습니다."));
      reader.readAsDataURL(blob);
    });
    try {
      return await invoke<string>("save_bytes", { dataBase64: dataUrl.slice(dataUrl.indexOf(",") + 1), filename });
    } catch (error) {
      throw new Error(String(error));
    }
  }
  const url = URL.createObjectURL(blob);
  try {
    return await downloadFile(url, filename);
  } finally {
    // The browser may only start reading it after the click.
    setTimeout(() => URL.revokeObjectURL(url), 60_000);
  }
}

/** The whole path of an entry of a project, with the separators of its root. */
export function joinProjectPath(rootPath: string, relPath: string): string {
  const windows = rootPath.includes("\\") && !rootPath.includes("/");
  const path = (windows ? relPath.replace(/\//g, "\\") : relPath).replace(windows ? /^\\+/ : /^\/+/, "");
  return path ? joinPath(rootPath, path) : rootPath;
}

/**
 * Whether the files of a project are on this machine. `localNodeId` is its id on
 * the connected server, see `findLocalNodeId`; null when it is not known there.
 */
export const isLocalProject = (projectNodeId: string, nodes: Node[], localNodeId: string | null): boolean =>
  localNodeId !== null && projectNodeId === localNodeId && nodes.some((n) => n.id === localNodeId);
