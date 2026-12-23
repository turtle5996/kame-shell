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
