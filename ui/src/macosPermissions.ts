import { invoke, isTauri } from "@tauri-apps/api/core";

/** As told by the desktop shell. */
interface ShellPermissions {
  supported: boolean;
  full_disk_access: boolean;
  accessibility: boolean | null;
  screen_recording: boolean | null;
}

/** `null` where it cannot be told. */
export interface MacosPermissions extends ShellPermissions {
  microphone: boolean | null;
}

export type PrivacyPane = "full_disk" | "files" | "accessibility" | "screen" | "microphone";

/**
 * The shell does not know about the microphone, and the webview only once it was
 * allowed or refused there: "prompt" says nothing about the System Settings.
 */
async function microphone(): Promise<boolean | null> {
  try {
    const { state } = await navigator.permissions.query({ name: "microphone" as PermissionName });
    return state === "prompt" ? null : state === "granted";
  } catch {
    return null;
  }
}

/** Never sets off a prompt. `null` outside of the macOS desktop app. */
export async function checkMacosPermissions(): Promise<MacosPermissions | null> {
  if (!isTauri()) return null;
  const found = await invoke<ShellPermissions>("macos_permissions");
  return found.supported ? { ...found, microphone: await microphone() } : null;
}

export const openMacosPrivacy = (pane: PrivacyPane) => invoke<void>("open_macos_privacy", { pane });
