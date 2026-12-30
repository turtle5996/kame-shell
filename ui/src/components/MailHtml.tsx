import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { sanitizeMailHtml } from "../google";
import { openExternal } from "./Markdown";

/**
 * Mails are made for a white page. The empty `target` of links is one the sandbox
 * blocks, so that no click can replace the mail with another page.
 */
const wrap = (html: string) => `<!doctype html>
<html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="script-src 'none'; object-src 'none';">
<meta name="referrer" content="no-referrer">
<base target="_blank">
<style>
html { color-scheme: light; background: #ffffff; }
body { background: #ffffff; color: #1f2328; padding: 16px; border-radius: 8px; font: 14px/1.6 system-ui, sans-serif; overflow-wrap: break-word; }
img { max-width: 100%; height: auto; }
html, body { height: auto !important; min-height: 0 !important; margin: 0 !important; }
html { overflow: hidden !important; }
</style></head><body>${html}</body></html>`;

/** A mail with a size that depends on its frame must not make it grow forever. */
const MAX_HEIGHT = 30_000;
const MAX_MEASURES = 500;

interface LinkArea {
  href: string;
  /** Only the first area of a link is a stop for the keyboard. */
  first: boolean;
  left: number;
  top: number;
  width: number;
  height: number;
}

function findLinkAreas(doc: Document): LinkArea[] {
  const areas: LinkArea[] = [];
  doc.querySelectorAll<HTMLAnchorElement>("a[href], area[href]").forEach((link) => {
    const href = link.getAttribute("href")!.trim();
    if (!/^(https?|mailto):/i.test(href)) return;
    const own: LinkArea[] = [];
    // An inline link does not span the image or block in it.
    for (const el of [link, ...link.querySelectorAll("*")]) {
      for (const { left, top, width, height } of el.getClientRects()) {
        if (width < 1 || height < 1) continue;
        const covered = own.some(
          (a) =>
            left >= a.left - 1 &&
            top >= a.top - 1 &&
            left + width <= a.left + a.width + 1 &&
            top + height <= a.top + a.height + 1,
        );
        if (!covered) own.push({ href, first: own.length === 0, left, top, width, height });
      }
    }
    areas.push(...own);
  });
  return areas;
}

/** The HTML body of a mail, as high as its content. */
export function MailHtml({ html, inert }: { html: string; inert: boolean }) {
  const page = useMemo(() => wrap(sanitizeMailHtml(html)), [html]);

  const box = useRef<HTMLDivElement>(null);
  const frame = useRef<HTMLIFrameElement>(null);
  const [links, setLinks] = useState<LinkArea[]>([]);

  const watched = useRef<{ doc: Document; stop: () => void } | null>(null);
  const watch = useCallback(() => {
    const el = frame.current;
    const doc = el?.contentDocument;
    if (!el || !doc?.body || doc.URL !== "about:srcdoc" || doc.readyState === "loading") return;
    if (watched.current?.doc === doc) return;
    watched.current?.stop();
    let left = MAX_MEASURES;
    const measure = () => {
      if (left-- <= 0) return;
      // A mail wider than the pane is scrolled around its frame, never within.
      el.style.width = "100%";
      const { scrollWidth } = doc.documentElement;
      if (scrollWidth > el.clientWidth) el.style.width = `${scrollWidth}px`;
      const height = Math.ceil(Math.max(doc.body.scrollHeight, doc.body.getBoundingClientRect().height));
      el.style.height = `${Math.min(height, MAX_HEIGHT)}px`;
      setLinks(findLinkAreas(doc));
    };
    // In the next frame: measuring changes the size of what is observed.
    let queued = 0;
    const measureSoon = () => {
      cancelAnimationFrame(queued);
      queued = requestAnimationFrame(measure);
    };
    const observer = new ResizeObserver(measureSoon);
    observer.observe(doc.body);
    if (box.current) observer.observe(box.current);
    // The load of an image does not bubble.
    doc.addEventListener("load", measureSoon, true);
    watched.current = {
      doc,
      stop: () => {
        cancelAnimationFrame(queued);
        observer.disconnect();
        doc.removeEventListener("load", measureSoon, true);
      },
    };
    measure();
  }, []);

  // `load` waits for every image, and one from a slow server may take long.
  useEffect(() => {
    const timer = setInterval(watch, 100);
    return () => {
      clearInterval(timer);
      watched.current?.stop();
      watched.current = null;
    };
  }, [watch]);

  return (
    <div ref={box} className="overflow-x-auto rounded-lg bg-white">
      <div className="relative w-fit min-w-full">
        <iframe
          ref={frame}
          title="메일 본문"
          sandbox="allow-same-origin"
          srcDoc={page}
          onLoad={watch}
          className={`block h-40 w-full border-0 ${inert ? "pointer-events-none" : ""}`}
        />
        {/* WebKit runs no listener in a frame without scripts, so the clicks are caught above it. */}
        {links.map((link, i) => (
          <a
            key={i}
            href={link.href}
            title={link.href}
            aria-label={link.href}
            aria-hidden={!link.first}
            tabIndex={link.first ? 0 : -1}
            draggable={false}
            onClick={(e) => {
              e.preventDefault();
              openExternal(link.href);
            }}
            style={{ left: link.left, top: link.top, width: link.width, height: link.height }}
            className={`absolute ${inert ? "pointer-events-none" : ""}`}
          />
        ))}
      </div>
    </div>
  );
}
