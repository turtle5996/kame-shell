// Addresses for the web preview, and where the pointer is on a captured page.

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

/** On this machine: a development server, which can be embedded. Other sites mostly refuse to be. */
export function isLocalhost(url: string): boolean {
  try {
    return /^(localhost|127\.0\.0\.1|\[::1\])$/.test(new URL(url).hostname);
  } catch {
    return false;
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
