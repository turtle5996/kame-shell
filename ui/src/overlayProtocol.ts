import type { TranscriptLine } from "./liveAudio";
import type { LiveStatus } from "./useLiveVoice";

export const DEFAULT_OVERLAY_SHORTCUT = "Alt+.";

export const OVERLAY_STATE_EVENT = "kame://overlay-state";
export const OVERLAY_LEVELS_EVENT = "kame://overlay-levels";
export const OVERLAY_CMD_EVENT = "kame://overlay-cmd";
export const OVERLAY_VISIBILITY_EVENT = "kame://overlay-visibility";

export interface OverlayState {
  status: LiveStatus;
  muted: boolean;
  backend: string | null;
  transcript: TranscriptLine[];
  toolStatus: string;
  error: string;
  activeNodeName: string;
  /** Data URL of an image, or app URL of a saved image or .model3.json; empty for the blue orb. */
  avatar: string;
  avatarKind?: AvatarKind;
  /** URL of the Cubism Core script, needed for live2d avatars. */
  cubismCoreUrl?: string;
  /** Background opacity of the overlay card (0 to 1). */
  opacity?: number;
  /** Size multiplier of the overlay window (0.5 to 4.0). */
  scale?: number;
  /** Whether the character is shown full body or face and shoulders. */
  framing?: OverlayFraming;
  /** Expression requested by the live call AI. */
  expression?: { name: string; seq: number } | null;
  defaultBackend: string | null;
}

export type AvatarKind = "image" | "live2d";
export type OverlayFraming = "bust" | "full";

const APP_PREFIXES = ["kamechar://localhost/", "http://kamechar.localhost/"];

/** Whether the overlay may show this URL as its character. */
export function isAvatarUrl(url: unknown, kind?: AvatarKind | ""): url is string {
  if (typeof url !== "string") return false;
  const app = APP_PREFIXES.some((p) => url.startsWith(p));
  if (kind === "live2d") return app && /\.model3\.json$/i.test(url);
  return app || url.startsWith("data:image/");
}

export interface OverlayAttachment {
  name: string;
  mimeType: string;
  /** Base64 payload (without data URL prefix) for images, or UTF-8 text content for text files. */
  data: string;
  size: number;
  kind: "image" | "text" | "binary";
}

export type OverlayCmd =
  | { type: "start" }
  | { type: "stop" }
  | { type: "toggle_mute" }
  | { type: "send_text"; text: string; attachments?: OverlayAttachment[] }
  | { type: "set_scale"; scale: number }
  | { type: "request_state" };

export interface OverlayLevels {
  mic: number;
  ai: number;
}

const MAC_NAMES: Record<string, string> = {
  Alt: "Option",
  Option: "Option",
  Meta: "Cmd",
  Super: "Cmd",
  Command: "Cmd",
  Cmd: "Cmd",
  CommandOrControl: "Cmd",
  CmdOrCtrl: "Cmd",
  Control: "Ctrl",
  Ctrl: "Ctrl",
};
const OTHER_NAMES: Record<string, string> = {
  Meta: "Win",
  Super: "Win",
  Command: "Win",
  Cmd: "Win",
  CommandOrControl: "Ctrl",
  CmdOrCtrl: "Ctrl",
  Control: "Ctrl",
  Option: "Alt",
};

const isMacPlatform = () => typeof navigator !== "undefined" && /mac/i.test(navigator.platform ?? "");

/** "Alt+." as the user reads it: "Option + ." on a Mac, "Alt + ." elsewhere. */
export function formatShortcut(shortcut: string, isMac: boolean = isMacPlatform()): string {
  const names = isMac ? MAC_NAMES : OTHER_NAMES;
  return shortcut
    .split("+")
    .map((part) => part.trim())
    .filter(Boolean)
    .map((part) => names[part] ?? part)
    .join(" + ");
}

const MODIFIER_KEYS = new Set(["Alt", "Control", "Shift", "Meta", "AltGraph", "OS"]);

/** The key's name as Tauri's global shortcut understands it; null when unusable. */
function keyName(e: KeyboardEvent): string | null {
  const { code, key } = e;
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit\d$/.test(code)) return code.slice(5);
  if (/^F\d{1,2}$/.test(code)) return code;
  const named: Record<string, string> = {
    Space: "Space",
    Enter: "Enter",
    Tab: "Tab",
    Backspace: "Backspace",
    Delete: "Delete",
    Escape: "Escape",
    ArrowUp: "Up",
    ArrowDown: "Down",
    ArrowLeft: "Left",
    ArrowRight: "Right",
    Home: "Home",
    End: "End",
    PageUp: "PageUp",
    PageDown: "PageDown",
    Period: ".",
    Comma: ",",
    Slash: "/",
    Backslash: "\\",
    Semicolon: ";",
    Quote: "'",
    Backquote: "`",
    Minus: "-",
    Equal: "=",
    BracketLeft: "[",
    BracketRight: "]",
  };
  if (named[code]) return named[code];
  if (key && key.length === 1) return key === " " ? "Space" : key.toUpperCase();
  return null;
}

/** A key press as a Tauri shortcut like "Alt+." or "Ctrl+Shift+Space"; null for modifiers alone. */
export function eventToShortcut(e: KeyboardEvent): string | null {
  if (MODIFIER_KEYS.has(e.key)) return null;
  const key = keyName(e);
  if (!key) return null;
  const parts: string[] = [];
  if (e.ctrlKey) parts.push("Ctrl");
  if (e.altKey) parts.push("Alt");
  if (e.shiftKey) parts.push("Shift");
  if (e.metaKey) parts.push("Meta");
  return [...parts, key].join("+");
}

export interface RectLike {
  left: number;
  right: number;
  top: number;
  bottom: number;
}

/** Whether a click at `(x, y)` in overlay CSS pixels should pass through to windows behind. */
export function shouldClickThrough(
  x: number,
  y: number,
  opts: {
    resizing: boolean;
    grip?: RectLike | null;
    hit?: ((x: number, y: number) => boolean) | null;
  },
): boolean {
  if (opts.resizing) return false;
  const g = opts.grip;
  if (g && x >= g.left && x <= g.right && y >= g.top && y <= g.bottom) return false;
  return !(opts.hit?.(x, y) ?? true);
}
