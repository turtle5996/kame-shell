/**
 * Images mentioned inside a message. While it is being written, a mention is a
 * single character that stands for the attachment itself, so it survives
 * editing and reordering; it is sent as `[Image #N]`, N being the place of the
 * image among those attached.
 */

/** Private-use characters, above those that icon fonts occupy. */
const FIRST_PILL = 0x108000;
const PILL = /[\u{108000}-\u{10fffd}]/gu;
/** A mention takes this much of a string. */
export const PILL_LENGTH = 2;

export const pillOf = (key: number) => String.fromCodePoint(FIRST_PILL + key);

/** Text from elsewhere must not bring characters that look like a mention. */
export const withoutPills = (text: string) => text.replace(PILL, "");

/** Text and the keys of the images between it, in order. */
export function splitDraft(draft: string): (string | number)[] {
  const parts: (string | number)[] = [];
  let end = 0;
  for (const { 0: pill, index } of draft.matchAll(PILL)) {
    if (index > end) parts.push(draft.slice(end, index));
    parts.push(pill.codePointAt(0)! - FIRST_PILL);
    end = index + pill.length;
  }
  if (end < draft.length) parts.push(draft.slice(end));
  return parts;
}

/** The images a draft mentions. */
export const mentionedKeys = (draft: string): ReadonlySet<number> =>
  new Set(splitDraft(draft).filter((part) => typeof part === "number"));

/** The number of every image by its key. Other files have none. */
export const numberImages = <K>(files: readonly { key: K; image: boolean }[]): ReadonlyMap<K, number> =>
  new Map(files.filter((f) => f.image).map((f, i) => [f.key, i + 1]));

/** The text that is sent. Images that are gone leave nothing behind. */
export const serializeDraft = (draft: string, numbers: ReadonlyMap<number, number>) =>
  splitDraft(draft)
    .map((part) => (typeof part === "string" ? part : numbers.has(part) ? `[Image #${numbers.get(part)}]` : ""))
    .join("");

/** Text and the numbers of the images between it. Numbers beyond `count` stay text. */
export function splitMarkers(text: string, count: number): (string | number)[] {
  const parts: (string | number)[] = [];
  let end = 0;
  for (const { 0: marker, 1: digits, index } of text.matchAll(/\[(?:Image|이미지) #(\d+)\]/gi)) {
    const number = Number(digits);
    if (number < 1 || number > count) continue;
    if (index > end) parts.push(text.slice(end, index));
    parts.push(number);
    end = index + marker.length;
  }
  if (end < text.length) parts.push(text.slice(end));
  return parts;
}

/** The reverse of `serializeDraft`, for text that is pasted back. */
export function restoreDraft(text: string, numbers: ReadonlyMap<number, number>): string {
  const keys = [...numbers.keys()];
  return splitMarkers(withoutPills(text), keys.length)
    .map((part) => (typeof part === "string" ? part : pillOf(keys[part - 1]!)))
    .join("");
}

/** A draft and where its cursor is. */
export interface Edit {
  text: string;
  cursor: number;
}

export const replaceRange = (draft: string, start: number, end: number, text: string): Edit => ({
  text: draft.slice(0, start) + text + draft.slice(end),
  cursor: start + text.length,
});

/** Mentions images in place of a selection, set apart from what follows. */
export function insertPills(draft: string, start: number, end: number, keys: readonly number[]): Edit {
  const spaced = draft[end] === " " ? end + 1 : end;
  return replaceRange(draft, start, spaced, keys.map((key) => `${pillOf(key)} `).join(""));
}

/** Moves a part of a draft to another place in it. The cursor ends up behind it. */
export function moveRange(draft: string, start: number, end: number, to: number): Edit {
  if (to >= start && to <= end) return { text: draft, cursor: end };
  const part = draft.slice(start, end);
  const rest = draft.slice(0, start) + draft.slice(end);
  return replaceRange(rest, to > end ? to - part.length : to, to > end ? to - part.length : to, part);
}

/** Moves the mention at `at`, along with the space that sets it apart. */
export function movePill(draft: string, at: number, to: number): Edit {
  const end = at + PILL_LENGTH;
  if (to >= at && to <= end) return { text: draft, cursor: end };
  const spaced = draft[end] === " " && (at === 0 || /\s/.test(draft[at - 1]!));
  const gone = spaced ? end + 1 : end;
  const rest = draft.slice(0, at) + draft.slice(gone);
  const target = to >= gone ? to - (gone - at) : Math.min(to, at);
  const pill = draft.slice(at, end);
  const moved = replaceRange(rest, target, target, /^\s/.test(rest.slice(target)) ? pill : `${pill} `);
  return { text: moved.text, cursor: target + PILL_LENGTH };
}

const graphemes = new Intl.Segmenter(undefined, { granularity: "grapheme" });

/** Moves the mention at `at` past the character or mention next to it. */
export function nudgePill(draft: string, at: number, direction: -1 | 1): Edit {
  const end = at + PILL_LENGTH;
  const neighbor =
    direction < 0
      ? graphemes.segment(draft.slice(0, at)).containing(at - 1)
      : graphemes.segment(draft.slice(end)).containing(0);
  const length = neighbor?.segment.length ?? 0;
  return moveRange(draft, at, end, direction < 0 ? at - length : end + length);
}

/** Puts one file right before or after another. */
export function moveFile<T extends { key: number }>(files: readonly T[], key: number, target: number, after: boolean): T[] {
  const moved = files.find((f) => f.key === key);
  if (!moved || key === target) return [...files];
  return files.flatMap((f) =>
    f.key === key ? [] : f.key !== target ? [f] : after ? [f, moved] : [moved, f],
  );
}

/** Typing with shorter pauses than this is undone at once. */
const TYPING_MS = 800;
const MAX_STEPS = 200;

/** Undo for a draft: the browser's own does not know about mentions. */
export class DraftHistory {
  private steps: Edit[] = [{ text: "", cursor: 0 }];
  private at = 0;
  private typedAt = -Infinity;

  record(step: Edit, typing = false, now = Date.now()) {
    if (step.text === this.steps[this.at]!.text) return;
    const same = typing && now - this.typedAt < TYPING_MS;
    this.steps.length = this.at + 1;
    if (same) this.steps[this.at] = step;
    else this.steps.push(step);
    if (this.steps.length > MAX_STEPS) this.steps.shift();
    this.at = this.steps.length - 1;
    this.typedAt = typing ? now : -Infinity;
  }

  /** Undefined when there is nothing to go back (or forward) to. */
  go(direction: -1 | 1): Edit | undefined {
    const step = this.steps[this.at + direction];
    if (step) this.at += direction;
    this.typedAt = -Infinity;
    return step;
  }
}
