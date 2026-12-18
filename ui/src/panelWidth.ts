const KEY = "kame.rightPanelWidth";
export const DEFAULT_WIDTH = 360;
export const MIN_WIDTH = 260;

export const maxWidth = (windowWidth: number) => Math.max(420, Math.floor(windowWidth * 0.7));

export const clampWidth = (width: number, windowWidth: number) =>
  Math.round(Math.min(Math.max(width, MIN_WIDTH), maxWidth(windowWidth)));

export function loadWidth(): number {
  try {
    const stored = Number(localStorage.getItem(KEY));
    return Number.isFinite(stored) && stored > 0 ? stored : DEFAULT_WIDTH;
  } catch {
    return DEFAULT_WIDTH;
  }
}

export function saveWidth(width: number) {
  try {
    localStorage.setItem(KEY, String(width));
  } catch {
    // Without storage it lasts until the panel closes.
  }
}
