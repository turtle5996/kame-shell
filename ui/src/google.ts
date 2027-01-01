import type { GoogleEvent, GoogleRequest } from "./types";

const AI_DATA_WARNING = /^\(아래는 Google에서 가져온 데이터입니다[^\n]*\)\n?/;

interface CacheEntry<T> {
  value: T;
  savedAt: number;
}

/** For days as plain dates, which are read as UTC. */
export const dayFormat = new Intl.DateTimeFormat("ko", { month: "long", day: "numeric", weekday: "short", timeZone: "UTC" });

/** Small in-memory LRU cache with stale-while-revalidate support. */
export class BoundedCache<T> {
  private readonly entries = new Map<string, CacheEntry<T>>();
  private readonly max: number;
  private readonly ttlMs: number;

  constructor(max: number, ttlMs: number) {
    this.max = max;
    this.ttlMs = ttlMs;
  }

  get(key: string, now = Date.now()): { value: T; fresh: boolean } | undefined {
    const entry = this.entries.get(key);
    if (!entry) return undefined;
    // Refresh insertion order for LRU eviction.
    this.entries.delete(key);
    this.entries.set(key, entry);
    return { value: entry.value, fresh: now - entry.savedAt < this.ttlMs };
  }

  set(key: string, value: T, now = Date.now()): void {
    this.entries.delete(key);
    this.entries.set(key, { value, savedAt: now });
    while (this.entries.size > this.max) {
      const oldest = this.entries.keys().next().value;
      if (oldest === undefined) break;
      this.entries.delete(oldest);
    }
  }

  delete(key: string): void {
    this.entries.delete(key);
  }

  clear(): void {
    this.entries.clear();
  }
}

/** Removes the AI prompt-injection banner when reading GoogleReply.text in the UI. */
export function stripAiWarning(text: string): string {
  return text.replace(AI_DATA_WARNING, "").trim();
}

/** The day in the zone the event is given in, not in that of this device. */
export function eventDay(event: GoogleEvent): string {
  return event.start.slice(0, 10);
}

export function formatEventTime(event: GoogleEvent): string {
  if (event.all_day) {
    return event.start === event.end ? "종일" : `종일 · ${event.end.slice(5).replace("-", "/")}까지`;
  }
  const endPrefix = event.end.slice(0, 10) === eventDay(event) ? "" : `${event.end.slice(5, 10).replace("-", "/")} `;
  return `${event.start.slice(11, 16)}–${endPrefix}${event.end.slice(11, 16)}`;
}

export interface EventFormValues {
  title: string;
  allDay: boolean;
  startDate: string;
  startTime: string;
  endDate: string;
  endTime: string;
  location: string;
  description: string;
}

export function eventFormDefaults(event?: GoogleEvent, today = localIsoDate()): EventFormValues {
  if (!event) {
    return {
      title: "",
      allDay: false,
      startDate: today,
      startTime: "09:00",
      endDate: today,
      endTime: "",
      location: "",
      description: "",
    };
  }
  if (event.all_day) {
    return {
      title: event.title,
      allDay: true,
      startDate: event.start.slice(0, 10),
      startTime: "",
      endDate: event.end.slice(0, 10),
      endTime: "",
      location: event.location ?? "",
      description: event.description ?? "",
    };
  }
  return {
    title: event.title,
    allDay: false,
    startDate: event.start.slice(0, 10),
    startTime: event.start.slice(11, 16),
    endDate: event.end.slice(0, 10),
    endTime: event.end.slice(11, 16),
    location: event.location ?? "",
    description: event.description ?? "",
  };
}

/** Builds a create or update request from form values, returning an error message if invalid. */
export function buildEventRequest(
  values: EventFormValues,
  editing?: GoogleEvent,
): { request: GoogleRequest } | { error: string } {
  const title = values.title.trim();
  if (!title) return { error: "일정 제목을 입력하세요." };
  const startDate = values.startDate.trim();
  if (!startDate) return { error: "시작 날짜를 입력하세요." };

  let start: string;
  let end: string | undefined;
  if (values.allDay) {
    start = startDate;
    const endDate = values.endDate.trim();
    if (endDate && endDate < startDate) {
      return { error: "끝 날짜가 시작 날짜보다 빠릅니다." };
    }
    end = endDate || startDate;
  } else {
    const startTime = values.startTime.trim();
    if (!startTime) return { error: "시작 시각을 입력하거나 종일 일정을 선택하세요." };
    start = `${startDate}T${startTime}`;
    const endDate = values.endDate.trim() || startDate;
    const endTime = values.endTime.trim();
    if (endTime) {
      end = `${endDate}T${endTime}`;
      if (end < start) return { error: "끝 시각이 시작 시각보다 빠릅니다." };
    }
  }

  const location = values.location.trim();
  const description = values.description.trim();
  if (editing) {
    return {
      request: {
        action: "update_event",
        id: editing.id,
        calendar: editing.calendar,
        title,
        start,
        ...(end && { end }),
        location,
        description,
      },
    };
  }
  return {
    request: {
      action: "create_event",
      title,
      start,
      ...(end && { end }),
      ...(location && { location }),
      ...(description && { description }),
    },
  };
}

export function formatSender(from: string): { name: string; address?: string } {
  const trimmed = from.trim();
  const match = trimmed.match(/^(.*?)<([^>]+)>$/);
  if (!match) return { name: trimmed || "(보낸 사람 없음)" };
  const rawName = match[1]!.trim().replace(/^["']|["']$/g, "");
  const address = match[2]!.trim();
  return { name: rawName || address, address: rawName ? address : undefined };
}

export function formatMailDate(dateText: string, now = new Date()): string {
  const ms = Date.parse(dateText);
  if (Number.isNaN(ms)) return dateText;
  const date = new Date(ms);
  const sameDay =
    date.getFullYear() === now.getFullYear() &&
    date.getMonth() === now.getMonth() &&
    date.getDate() === now.getDate();
  if (sameDay) {
    return date.toLocaleTimeString("ko", { hour: "2-digit", minute: "2-digit", hour12: false });
  }
  if (date.getFullYear() === now.getFullYear()) {
    return `${date.getMonth() + 1}. ${date.getDate()}.`;
  }
  return `${date.getFullYear()}. ${date.getMonth() + 1}. ${date.getDate()}.`;
}

export function localIsoDate(date = new Date()): string {
  return date.toLocaleDateString("sv");
}

export function driveKindLabel(mimeType: string): string {
  switch (mimeType) {
    case FOLDER_MIME:
      return "폴더";
    case "application/vnd.google-apps.document":
      return "Google 문서";
    case "application/vnd.google-apps.spreadsheet":
      return "Google 스프레드시트";
    case "application/vnd.google-apps.presentation":
      return "Google 프레젠테이션";
    default:
      return mimeType.split("/").pop() ?? mimeType;
  }
}

export const FOLDER_MIME = "application/vnd.google-apps.folder";

/** Docs, Sheets and the like have no bytes of their own to download. */
export const isWorkspaceMime = (mime: string): boolean => mime.startsWith("application/vnd.google-apps.");

const PREVIEWABLE_IMAGES = new Set([
  "image/png",
  "image/jpeg",
  "image/gif",
  "image/webp",
  "image/bmp",
  "image/avif",
]);

export function isPreviewableImageMime(mime: string): boolean {
  return PREVIEWABLE_IMAGES.has(mime.split(";")[0]!.trim().toLowerCase());
}

export function formatFileSize(bytes?: number | null): string {
  if (bytes == null || !Number.isFinite(bytes) || bytes < 0) return "";
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit++;
  }
  return `${value.toFixed(value < 10 ? 1 : 0)} ${units[unit]}`;
}

export interface MonthDay {
  isoDate: string;
  day: number;
  inMonth: boolean;
  isToday: boolean;
  /** 0 is Sunday. */
  weekday: number;
}

/** The weeks that cover a month, Sunday first: 5 of them, or 6 when needed. */
export function buildMonthGrid(year: number, monthIndex0: number, todayIso = localIsoDate()): MonthDay[] {
  // In UTC, so that no change to summer time skips or repeats a day.
  const first = new Date(Date.UTC(year, monthIndex0, 1));
  const lead = first.getUTCDay();
  const daysInMonth = new Date(Date.UTC(year, monthIndex0 + 1, 0)).getUTCDate();
  const count = lead + daysInMonth > 35 ? 42 : 35;
  return Array.from({ length: count }, (_, i) => {
    const date = new Date(Date.UTC(year, monthIndex0, 1 - lead + i));
    const isoDate = date.toISOString().slice(0, 10);
    return {
      isoDate,
      day: date.getUTCDate(),
      inMonth: date.getUTCMonth() === first.getUTCMonth(),
      isToday: isoDate === todayIso,
      weekday: i % 7,
    };
  });
}

/** Those that touch the day, the ones without a time first. */
export function eventsForDay(events: GoogleEvent[], isoDate: string): GoogleEvent[] {
  return events
    .filter((event) => {
      const start = eventDay(event);
      const end = event.end.slice(0, 10);
      if (isoDate < start || isoDate > end) return false;
      // What ends at midnight does not reach into that day.
      const endsAtMidnight = !event.all_day && end > start && event.end.slice(11, 16) === "00:00";
      return !(endsAtMidnight && isoDate === end);
    })
    .sort((a, b) => Number(b.all_day) - Number(a.all_day) || a.start.localeCompare(b.start));
}

/** Splits text at its web addresses. */
export function splitLinks(text: string): { text: string; href?: string }[] {
  const parts: { text: string; href?: string }[] = [];
  let at = 0;
  for (const match of text.matchAll(/https?:\/\/[^\s<>"]+/gi)) {
    let href = match[0];
    // Punctuation after an address is not part of it, unless it closes a bracket within.
    for (;;) {
      const last = href.at(-1)!;
      const closes = last === ")" && href.split("(").length >= href.split(")").length;
      if (closes || !/[.,;:!?'\])}]/.test(last)) break;
      href = href.slice(0, -1);
    }
    if (!/^https?:\/\/./i.test(href)) continue;
    if (match.index > at) parts.push({ text: text.slice(at, match.index) });
    parts.push({ text: href, href });
    at = match.index + href.length;
  }
  if (at < text.length) parts.push({ text: text.slice(at) });
  return parts;
}

/** Removed with all they contain. A `form` only loses its tags: some mails are wrapped in one. */
const DROPPED = ["script", "noscript", "iframe", "object", "embed", "applet", "frame", "frameset", "base", "meta"];
const URL_ATTRIBUTES = new Set(["href", "src", "action", "formaction", "xlink:href", "poster", "background"]);

function isUnsafeUrl(value: string): boolean {
  // Browsers skip white space and control characters in a scheme.
  const url = value.replace(/[\u0000-\u0020\u007f-\u00a0]/g, "").toLowerCase();
  return /^(javascript|vbscript):/.test(url) || (url.startsWith("data:") && !url.startsWith("data:image/"));
}

/** `target` goes as well, so that no link can replace the page of the mail. */
const isUnsafeAttribute = (name: string, value: string): boolean =>
  /^on/i.test(name) ||
  name.toLowerCase() === "target" ||
  (URL_ATTRIBUTES.has(name.toLowerCase()) && isUnsafeUrl(value));

/**
 * The styles and the content of an HTML mail without what could run or navigate.
 * It is still only to be shown in a sandboxed frame.
 */
export function sanitizeMailHtml(html: string): string {
  if (typeof DOMParser === "undefined") return sanitizeMailText(html);
  const doc = new DOMParser().parseFromString(html, "text/html");
  doc.querySelectorAll(DROPPED.join(",")).forEach((el) => el.remove());
  doc.querySelectorAll("form").forEach((el) => el.replaceWith(...el.childNodes));
  doc.querySelectorAll("*").forEach((el) => {
    for (const { name, value } of [...el.attributes]) {
      if (isUnsafeAttribute(name, value)) el.removeAttribute(name);
    }
  });
  const styles = [...doc.head.querySelectorAll("style")].map((el) => el.outerHTML).join("");
  return styles + doc.body.innerHTML;
}

const codePoint = (code: number) => (code > 0 && code <= 0x10ffff ? String.fromCodePoint(code) : "");

const decodeEntities = (value: string): string =>
  value
    .replace(/&#x([0-9a-f]+);?/gi, (_, hex: string) => codePoint(parseInt(hex, 16)))
    .replace(/&#(\d+);?/g, (_, dec: string) => codePoint(Number(dec)))
    .replace(/&colon;/gi, ":")
    .replace(/&(tab|newline);/gi, "");

/** The same without a DOM. */
function sanitizeMailText(html: string): string {
  const names = DROPPED.join("|");
  const passes = [
    /<!--[\s\S]*?(?:-->|$)/g,
    /<(script|noscript|iframe|object|applet|frameset)\b[^>]*>[\s\S]*?<\/\1\s*>/gi,
    new RegExp(`</?(?:${names}|form)\\b[^>]*(?:>|$)`, "gi"),
  ];
  let clean = html;
  // Removing one tag can put together another.
  for (let before = ""; before !== clean; ) {
    before = clean;
    for (const pass of passes) clean = clean.replace(pass, "");
  }
  return clean.replace(
    /<([a-z][^\s/>]*)((?:"[^"]*"|'[^']*'|[^'">])*)>/gi,
    (_, tag: string, attributes: string) =>
      `<${tag}${attributes.replace(
        /[\s/]+([^\s=>"'/]+)(?:\s*=\s*("[^"]*"|'[^']*'|[^\s"'>]+))?/g,
        (whole, name: string, quoted = "") =>
          isUnsafeAttribute(name, decodeEntities(quoted.replace(/^(["'])([\s\S]*)\1$/, "$2"))) ? "" : whole,
      )}>`,
  );
}
