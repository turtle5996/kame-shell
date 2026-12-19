// Addresses for the AI's browser, where the pointer is on its page, and what goes to it.

import type { BrowserKeyInput } from "./api";
import type { BrowserViewport } from "./types";

export const DESKTOP: BrowserViewport = { width: 1280, height: 800, mobile: false };
export const MOBILE: BrowserViewport = { width: 390, height: 844, mobile: true };
export const viewportOf = (mobile: boolean) => (mobile ? MOBILE : DESKTOP);

const LOCAL_HOST =
  /^(localhost|.+\.(localhost|local)|127\.[\d.]+|0\.0\.0\.0|10\.[\d.]+|192\.168\.[\d.]+|172\.(1[6-9]|2\d|3[01])\.[\d.]+|\[.*\])$/;

/** What was typed as a full URL, or null when it is not an HTTP address. */
export function toUrl(input: string): string | null {
  let text = input.trim();
  if (!text || /\s/.test(text)) return null;
  if (/^:?\d{2,5}(\/|$)/.test(text)) text = `localhost:${text.replace(/^:/, "")}`;
  try {
    if (/^[a-z][a-z\d+.-]*:\/\//i.test(text)) {
      const url = new URL(text);
      return /^https?:$/.test(url.protocol) ? url.href : null;
    }
    const url = new URL(`http://${text}`);
    const local = LOCAL_HOST.test(url.hostname) || !url.hostname.includes(".");
    return local ? url.href : new URL(`https://${text}`).href;
  } catch {
    return null;
  }
}

export interface Point {
  x: number;
  y: number;
}

/** A point of the window on the page shown in `box`, whose viewport is `width` by `height` CSS pixels. */
export function toPagePoint(
  { x, y }: Point,
  box: { left: number; top: number; width: number; height: number },
  { width, height }: { width: number; height: number },
): Point {
  const along = (offset: number, shown: number, size: number) =>
    shown > 0 ? Math.round(Math.min(Math.max(offset / shown, 0), 1) * Math.max(0, size - 1)) : 0;
  return { x: along(x - box.left, box.width, width), y: along(y - box.top, box.height, height) };
}

/** Input for the page, sent one request at a time in the order it was made. */
export type PageInput =
  | BrowserKeyInput
  | { click: Point; button: "left" | "right" }
  | { scroll: Point; deltaX: number; deltaY: number };

/** Adds input to what waits to be sent. Text typed in a row goes as one request. */
export function queueInput(queue: readonly PageInput[], input: PageInput): PageInput[] {
  const last = queue.at(-1);
  if ("text" in input && last && "text" in last) return [...queue.slice(0, -1), { text: last.text + input.text }];
  return [...queue, input];
}

/** Keys the page knows by name. Others type their character. */
const NAMED_KEYS = new Set([
  "Enter", "Backspace", "Tab", "Escape", "Delete", "Insert", "ArrowLeft", "ArrowUp", "ArrowRight",
  "ArrowDown", "PageUp", "PageDown", "End", "Home",
]);

/** What a key pressed on the page's picture sends to it; null for shortcuts and keys it does not know. */
export function keyInput(e: { key: string; ctrlKey: boolean; metaKey: boolean; altKey: boolean }): BrowserKeyInput | null {
  if (e.ctrlKey || e.metaKey || e.altKey) return null;
  if (NAMED_KEYS.has(e.key)) return { key: e.key };
  return [...e.key].length === 1 ? { text: e.key } : null;
}
