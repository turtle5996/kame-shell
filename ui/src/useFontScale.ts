import { useEffect, useRef } from "react";

/** Text size in percent. */
export const MIN_FONT_SCALE = 80;
export const MAX_FONT_SCALE = 150;
export const DEFAULT_FONT_SCALE = 100;
export const FONT_SCALE_STEP = 10;

const ROOT_PX = 16;

export type FontScaleChange = "up" | "down" | "reset";

/** A whole percentage in range; the default for anything that is not a number. */
export function clampFontScale(scale: unknown): number {
  if (typeof scale !== "number" || Number.isNaN(scale)) return DEFAULT_FONT_SCALE;
  return Math.min(MAX_FONT_SCALE, Math.max(MIN_FONT_SCALE, Math.round(scale)));
}

export function changeFontScale(scale: number, change: FontScaleChange): number {
  if (change === "reset") return DEFAULT_FONT_SCALE;
  return clampFontScale(scale + (change === "up" ? FONT_SCALE_STEP : -FONT_SCALE_STEP));
}

/** Font size of the root element, which every `rem` follows. */
export const rootFontSize = (scale: number) => `${(clampFontScale(scale) / 100) * ROOT_PX}px`;

export function applyFontScale(scale: number) {
  document.documentElement.style.fontSize = rootFontSize(scale);
}

type Keys = Pick<KeyboardEvent, "key" | "metaKey" | "ctrlKey" | "altKey">;

/** What a key press asks for, if it is one of the zoom shortcuts. */
export function fontScaleShortcut(e: Keys): FontScaleChange | undefined {
  if (!(e.metaKey || e.ctrlKey) || e.altKey) return undefined;
  if (e.key === "=" || e.key === "+") return "up";
  if (e.key === "-" || e.key === "_") return "down";
  if (e.key === "0") return "reset";
  return undefined;
}

/** Calls back for ⌘/Ctrl with +, - and 0, wherever the focus is. */
export function useFontScaleShortcuts(onChange: (change: FontScaleChange) => void) {
  const latest = useRef(onChange);
  useEffect(() => {
    latest.current = onChange;
  });
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const change = fontScaleShortcut(e);
      if (!change) return;
      e.preventDefault();
      latest.current(change);
    };
    // Capturing, so that no field or dialog can swallow the keys first.
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, []);
}
