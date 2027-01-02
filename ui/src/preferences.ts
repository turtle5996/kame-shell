import { useSyncExternalStore } from "react";
import type { LiveCallServer } from "./connection";
import {
  type AvatarKind,
  DEFAULT_LIVE_CALL_SHORTCUT,
  DEFAULT_MIC_SHORTCUT,
  DEFAULT_OVERLAY_SHORTCUT,
  isAvatarUrl,
  type OverlayFraming,
} from "./overlayProtocol";
import { isSoundId, type SoundId } from "./sound";
import { applyFontScale, clampFontScale, DEFAULT_FONT_SCALE } from "./useFontScale";

/** Animations: as the system asks for, or always on or off. */
export type MotionMode = "system" | "on" | "off";

export type MusicDuckingMode = "smart" | "ai_only" | "off";

/** Whether quotas are told by what is left or by what is used. */
export type QuotaDisplayMode = "remaining" | "used";

/** Choices of this window only; everything else is stored by the server. */
export interface Preferences {
  /** Server that is chosen first in forms; the Main Host when empty, as it is after changing that. */
  defaultHostId: string;
  density: "low" | "normal" | "high";
  motion: MotionMode;
  compact: boolean;
  /** Text size in percent, from MIN_FONT_SCALE to MAX_FONT_SCALE. */
  fontScale: number;
  soundId: SoundId;
  /** From MIN_VOLUME to 1. */
  soundVolume: number;
  /** Play when an AI finishes answering. */
  soundOnReply: boolean;
  /** Play when a task is done. */
  soundOnTask: boolean;
  /** Stay silent while the user is looking at this window. */
  soundOnlyBackground: boolean;
  /** Microphone of the voice input; the system's when empty. */
  micDeviceId: string;
  /** Speaker of the voice output; the system's when empty. */
  speakerDeviceId: string;
  /** Input gain for live voice microphone capture (0 to MAX_AUDIO_GAIN). */
  micVolume: number;
  /** Output gain for live voice (Gemini Live / OpenAI Realtime) playback (0 to MAX_AUDIO_GAIN). */
  liveVoiceVolume: number;
  liveMusicAutoplay: boolean;
  liveMusicVolume: number;
  liveMusicDucking: MusicDuckingMode;
  /** Where live calls run. */
  liveCallServer: LiveCallServer;
  /** Global shortcut that mutes and unmutes the microphone; taken only during a live call. */
  micShortcut: string;
  /** Global shortcut that starts and ends a live call. */
  liveCallShortcutEnabled: boolean;
  liveCallShortcut: string;
  quotaDisplayMode: QuotaDisplayMode;
  /** The macOS permissions were offered once; they stay in the settings. */
  permissionsOnboardingDismissed: boolean;
  /** Ids of the projects that come first in the sidebar. */
  pinnedProjects: string[];
  /** Floating voice overlay can be called by its shortcut. */
  overlayEnabled: boolean;
  /** Automatically start a live voice call when the floating overlay opens. */
  overlayAutoCall: boolean;
  overlayShortcut: string;
  /** Data URL of a PNG/GIF/WebP character for the overlay; the blue orb when empty. */
  overlayAvatar: string;
  /** What overlayAvatar points at; "" means the blue orb. */
  overlayAvatarKind: "" | AvatarKind;
  /** Id of the stored character in the local library (Tauri). */
  overlayAvatarId: string;
  /** Background opacity of the floating overlay (0 to 1). */
  overlayOpacity: number;
  /** Size multiplier of the floating overlay. */
  overlayScale: number;
  overlayFraming: OverlayFraming;
  /** Draw the AI's virtual cursor on this computer while it uses it. */
  directCuEnabled: boolean;
  directCuFocus: boolean;
  directCuLiveWake: "name" | "context";
  directCuSound: boolean;
  pointerEnabled: boolean;
  pointerShape: PointerShape;
}

export type PointerShape = "arrow" | "clover" | "dot";
export const POINTER_SHAPES: readonly PointerShape[] = ["arrow", "clover", "dot"];

export const MIN_VOLUME = 0.1;
export const MAX_AUDIO_GAIN = 2;
const DEFAULT_OVERLAY_OPACITY = 0.9;
const DEFAULT_OVERLAY_SCALE = 1.2;
export const MIN_OVERLAY_SCALE = 0.5;
export const MAX_OVERLAY_SCALE = 10;

export function clampOverlayScale(value: unknown, fallback = DEFAULT_OVERLAY_SCALE): number {
  return typeof value === "number" && Number.isFinite(value)
    ? Math.min(MAX_OVERLAY_SCALE, Math.max(MIN_OVERLAY_SCALE, value))
    : fallback;
}

function clampOverlayOpacity(value: unknown, fallback = DEFAULT_OVERLAY_OPACITY): number {
  return typeof value === "number" && Number.isFinite(value)
    ? Math.min(1, Math.max(0, value))
    : fallback;
}

export function clampMusicVolume(value: unknown): number {
  return typeof value === "number" && Number.isFinite(value) ? Math.min(1, Math.max(0, value)) : 0.6;
}

function musicDuckingMode(value: unknown): MusicDuckingMode {
  return value === "ai_only" || value === "off" ? value : "smart";
}

function clampAudioGain(value: unknown, fallback = 1): number {
  return typeof value === "number" && Number.isFinite(value)
    ? Math.min(MAX_AUDIO_GAIN, Math.max(0, value))
    : fallback;
}

/** Hub particles relative to the normal amount. */
export const DENSITY: Record<Preferences["density"], number> = { low: 0.45, normal: 1, high: 1.6 };

const KEY = "kame.preferences";
const DEFAULTS: Preferences = {
  defaultHostId: "",
  density: "normal",
  motion: "system",
  compact: false,
  fontScale: DEFAULT_FONT_SCALE,
  soundId: "chime",
  soundVolume: 0.5,
  soundOnReply: true,
  soundOnTask: true,
  soundOnlyBackground: false,
  micDeviceId: "",
  speakerDeviceId: "",
  micVolume: 1,
  liveVoiceVolume: 1,
  liveMusicAutoplay: false,
  liveMusicVolume: 0.6,
  liveMusicDucking: "smart",
  liveCallServer: "auto",
  micShortcut: DEFAULT_MIC_SHORTCUT,
  liveCallShortcutEnabled: true,
  liveCallShortcut: DEFAULT_LIVE_CALL_SHORTCUT,
  quotaDisplayMode: "remaining",
  permissionsOnboardingDismissed: false,
  pinnedProjects: [],
  overlayEnabled: true,
  overlayAutoCall: true,
  overlayShortcut: DEFAULT_OVERLAY_SHORTCUT,
  overlayAvatar: "",
  overlayAvatarKind: "",
  overlayAvatarId: "",
  overlayOpacity: DEFAULT_OVERLAY_OPACITY,
  overlayScale: DEFAULT_OVERLAY_SCALE,
  overlayFraming: "full",
  directCuEnabled: false,
  directCuFocus: false,
  directCuLiveWake: "name",
  directCuSound: true,
  pointerEnabled: true,
  pointerShape: "arrow",
};

/** Older versions stored a switch, whose "on" did not overrule the system. */
function motionMode(stored: unknown): MotionMode {
  if (stored === "on" || stored === "off" || stored === "system") return stored;
  return stored === false ? "off" : "system";
}

function loadAvatar(stored: Partial<Preferences>): Pick<Preferences, "overlayAvatar" | "overlayAvatarKind" | "overlayAvatarId"> {
  const kind = stored.overlayAvatarKind === "live2d" ? "live2d" : "image";
  if (!isAvatarUrl(stored.overlayAvatar, kind) || !stored.overlayAvatar) {
    return { overlayAvatar: "", overlayAvatarKind: "", overlayAvatarId: "" };
  }
  return {
    overlayAvatar: stored.overlayAvatar,
    overlayAvatarKind: kind,
    overlayAvatarId: typeof stored.overlayAvatarId === "string" ? stored.overlayAvatarId : "",
  };
}

function load(): Preferences {
  try {
    const stored = JSON.parse(localStorage.getItem(KEY) ?? "{}") as Partial<Preferences>;
    return {
      defaultHostId: typeof stored.defaultHostId === "string" ? stored.defaultHostId : "",
      density: stored.density && Object.hasOwn(DENSITY, stored.density) ? stored.density : "normal",
      motion: motionMode(stored.motion),
      compact: stored.compact === true,
      fontScale: clampFontScale(stored.fontScale),
      soundId: isSoundId(stored.soundId) ? stored.soundId : DEFAULTS.soundId,
      soundVolume:
        typeof stored.soundVolume === "number"
          ? Math.min(1, Math.max(MIN_VOLUME, stored.soundVolume))
          : DEFAULTS.soundVolume,
      soundOnReply: stored.soundOnReply !== false,
      soundOnTask: stored.soundOnTask !== false,
      soundOnlyBackground: stored.soundOnlyBackground === true,
      micDeviceId: typeof stored.micDeviceId === "string" ? stored.micDeviceId : "",
      speakerDeviceId: typeof stored.speakerDeviceId === "string" ? stored.speakerDeviceId : "",
      micVolume: clampAudioGain(stored.micVolume),
      liveVoiceVolume: clampAudioGain(stored.liveVoiceVolume),
      liveMusicAutoplay: stored.liveMusicAutoplay === true,
      liveMusicVolume: clampMusicVolume(stored.liveMusicVolume),
      liveMusicDucking: musicDuckingMode(stored.liveMusicDucking),
      liveCallServer:
        stored.liveCallServer === "hub" || stored.liveCallServer === "local" ? stored.liveCallServer : "auto",
      micShortcut:
        typeof stored.micShortcut === "string" && stored.micShortcut ? stored.micShortcut : DEFAULT_MIC_SHORTCUT,
      liveCallShortcutEnabled: stored.liveCallShortcutEnabled !== false,
      liveCallShortcut:
        typeof stored.liveCallShortcut === "string" && stored.liveCallShortcut
          ? stored.liveCallShortcut
          : DEFAULT_LIVE_CALL_SHORTCUT,
      quotaDisplayMode: stored.quotaDisplayMode === "used" ? "used" : "remaining",
      permissionsOnboardingDismissed: stored.permissionsOnboardingDismissed === true,
      pinnedProjects: Array.isArray(stored.pinnedProjects)
        ? stored.pinnedProjects.filter((id) => typeof id === "string")
        : [],
      overlayEnabled: stored.overlayEnabled !== false,
      overlayAutoCall: stored.overlayAutoCall !== false,
      overlayShortcut:
        typeof stored.overlayShortcut === "string" && stored.overlayShortcut
          ? stored.overlayShortcut
          : DEFAULT_OVERLAY_SHORTCUT,
      ...loadAvatar(stored),
      overlayOpacity: clampOverlayOpacity(stored.overlayOpacity),
      overlayScale: clampOverlayScale(stored.overlayScale),
      overlayFraming: stored.overlayFraming === "bust" ? "bust" : "full",
      directCuEnabled: stored.directCuEnabled === true,
      directCuFocus: stored.directCuFocus === true,
      directCuLiveWake: stored.directCuLiveWake === "context" ? "context" : "name",
      directCuSound: stored.directCuSound !== false,
      pointerEnabled: stored.pointerEnabled !== false,
      pointerShape: POINTER_SHAPES.find((s) => s === stored.pointerShape) ?? "arrow",
    };
  } catch {
    return DEFAULTS;
  }
}

/** styles.css reads these. */
function apply({ motion, compact, fontScale }: Preferences) {
  Object.assign(document.documentElement.dataset, { motion, compact });
  if (document.documentElement.dataset.overlay !== "true") {
    applyFontScale(fontScale);
  }
  // The 13px and 12px of styles.css, but in rem: inherited text has to scale too.
  document.body.style.fontSize = compact ? "0.75rem" : "0.8125rem";
}

let current = load();
apply(current);
const listeners = new Set<() => void>();

export function setPreferences(change: Partial<Preferences>) {
  current = { ...current, ...change };
  current.fontScale = clampFontScale(current.fontScale);
  current.micVolume = clampAudioGain(current.micVolume);
  current.liveVoiceVolume = clampAudioGain(current.liveVoiceVolume);
  current.liveMusicVolume = clampMusicVolume(current.liveMusicVolume);
  current.liveMusicDucking = musicDuckingMode(current.liveMusicDucking);
  current.overlayOpacity = clampOverlayOpacity(current.overlayOpacity);
  current.overlayScale = clampOverlayScale(current.overlayScale);
  apply(current);
  try {
    localStorage.setItem(KEY, JSON.stringify(current));
  } catch {
    // Without storage they last until the window closes.
  }
  listeners.forEach((listener) => listener());
}

const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => void listeners.delete(listener);
};

/** For code outside of components. */
export const getPreferences = () => current;

export const usePreferences = () => useSyncExternalStore(subscribe, () => current, () => current);

/** Windows asks for it when "Animation effects" is off, macOS with "Reduce motion". */
const reduced = typeof matchMedia === "function" ? matchMedia("(prefers-reduced-motion: reduce)") : undefined;
const subscribeReduced = (listener: () => void) => {
  reduced?.addEventListener("change", listener);
  return () => reduced?.removeEventListener("change", listener);
};

/** The system asks for less motion. */
export const useSystemReducesMotion = () =>
  useSyncExternalStore(subscribeReduced, () => reduced?.matches ?? false, () => false);

/** Whether things move, after the setting and the system. */
export function useMotion(): boolean {
  const { motion } = usePreferences();
  const systemReduces = useSystemReducesMotion();
  return motion === "on" || (motion === "system" && !systemReduces);
}
