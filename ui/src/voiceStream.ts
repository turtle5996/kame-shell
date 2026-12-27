// Reading a reply out while it is still being written: cutting the text into
// sentences, and fetching the next ones while one is being said.

const CODE_NOTICE = "코드는 화면을 확인하세요.";
/** Of one reply, in characters. */
const MAX_SPOKEN = 1_500;
/** A sentence that gets longer than this is cut at a comma or space. */
const MAX_SENTENCE = 120;
const MIN_CUT = 40;

/** Drops actions such as `[웃으며]`, but keeps `a[i]`, `[1]` and the words of `` `[section]` ``. */
function stripActions(text: string): string {
  return text.replace(/\[([^[\]\n]*)\]/g, (group: string, inner: string, at: number) => {
    const before = text[at - 1] ?? "";
    if (!/\p{L}/u.test(inner) || /\w/.test(before)) return group;
    return before === "`" ? inner : "";
  });
}

/** The same rules as the server's: code stays on the screen, only prose is read out. */
export function cleanForSpeech(markdown: string): string {
  return stripActions(markdown.replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1"))
    .replace(/https?:\/\/[^\s)>\]]+/g, "")
    .replace(/^[ \t]*(?:#{1,6}|>|[-*+])[ \t]+/gm, "")
    .replace(/^[ \t]*[-*_]{3,}[ \t]*$/gm, "")
    .replace(/\*+|`+|~~/g, "")
    .replace(/[ \t]+/g, " ")
    .replace(/\s*\n\s*/g, "\n")
    .trim();
}

/** The end of a sentence, as far as it can be told without what follows the white space. */
const ENDINGS = /[.!?…]+[)\]"'”’*_`~]*(?=\s)|[。！？]+[)\]"'”’*_`~]*|[요다까죠][*_`~]*(?=[ \t]*\n)|\n[ \t]*\n/g;
/** `1.` of a list, and abbreviations. */
const NOT_AN_ENDING = /(?:^|\n)[ \t>*+-]*\d+\.$|(?:^|[\s(])(?:e\.g|i\.e|vs|Dr|Mr|Mrs|Ms)\.$/;
/** Inside of `[text](address)`, which can only be cleaned as a whole. */
const IN_LINK = /\[[^\]\n]*$|\]\([^)\s]*$/;
const OPENING = /`{3,}|(?:^|\n)[ \t]*~{3,}/;

/** Where the first sentence ends, or -1 if it goes on. */
function sentenceEnd(text: string): number {
  for (const match of text.matchAll(ENDINGS)) {
    const end = match.index + match[0].length;
    const before = text.slice(0, end);
    if (!NOT_AN_ENDING.test(before) && !IN_LINK.test(before)) return end;
    if (end > MAX_SENTENCE) break;
  }
  return -1;
}

/** Where to cut a long sentence, or -1 if there is no place for it yet. */
function softCut(text: string): number {
  let space = -1;
  for (let at = MAX_SENTENCE; at >= MIN_CUT; at--) {
    if (!/\s/.test(text[at]!) || IN_LINK.test(text.slice(0, at))) continue;
    if (/[,;:，、]/.test(text[at - 1]!)) return at;
    if (space < 0) space = at;
  }
  if (space >= 0) return space;
  for (let at = MAX_SENTENCE + 1; at < text.length; at++) {
    if (/\s/.test(text[at]!) && !IN_LINK.test(text.slice(0, at))) return at;
  }
  return -1;
}

/**
 * Takes a Markdown reply in pieces of any size and gives its sentences, ready
 * to be said, as soon as each is complete.
 */
export class SentenceBuffer {
  /** What is not given out yet. */
  #text = "";
  /** The code block that the text is in. */
  #fence: { char: string; length: number; opening: boolean } | null = null;
  #spoken = 0;

  /** The sentences that `delta` completes. */
  push(delta: string): string[] {
    this.#text += delta;
    return this.#take(false);
  }

  /** What is left once the reply has ended. */
  flush(): string[] {
    const rest = this.#take(true);
    this.#text = "";
    this.#fence = null;
    return rest;
  }

  #take(final: boolean): string[] {
    const out: string[] = [];
    for (;;) {
      if (this.#fence) {
        if (!this.#skipCode(this.#fence)) return out;
        continue;
      }
      const match = OPENING.exec(this.#text);
      if (!match) {
        this.#text = this.#sentences(this.#text, final, out);
        return out;
      }
      const end = match.index + match[0].length;
      const complete = final || end < this.#text.length;
      // The prose before a code block has ended, whatever it ends with.
      this.#sentences(this.#text.slice(0, match.index), true, out);
      // More of the same characters may follow, and they count.
      this.#text = this.#text.slice(complete ? end : match.index);
      if (!complete) return out;
      const fence = match[0].trim();
      this.#fence = { char: fence[0]!, length: fence.length, opening: true };
      this.#say(CODE_NOTICE, out);
    }
  }

  /** Drops code up to the end of the block. Says whether there may be more to do. */
  #skipCode(fence: { char: string; length: number; opening: boolean }): boolean {
    const newline = this.#text.indexOf("\n");
    const line = newline < 0 ? this.#text : this.#text.slice(0, newline);
    if (fence.opening && fence.char === "`") {
      // ```x``` within a line.
      const close = line.indexOf("`".repeat(fence.length));
      if (close >= 0) {
        this.#text = this.#text.slice(close + fence.length).replace(/^`+/, "");
        this.#fence = null;
        return true;
      }
    }
    if (newline < 0) return false;
    const bare = line.trim();
    if (!fence.opening && bare.length >= fence.length && bare === fence.char.repeat(bare.length)) {
      this.#fence = null;
    }
    fence.opening = false;
    this.#text = this.#text.slice(newline + 1);
    return true;
  }

  /** Gives out the sentences in `text` and returns the unfinished rest. */
  #sentences(text: string, final: boolean, out: string[]): string {
    for (;;) {
      text = text.trimStart();
      let end = sentenceEnd(text);
      if ((end < 0 ? text.length : end) > MAX_SENTENCE) {
        const cut = softCut(text);
        if (cut >= 0 && (end < 0 || cut < end)) end = cut;
      }
      if (end < 0) break;
      this.#say(text.slice(0, end), out);
      text = text.slice(end);
    }
    if (!final) return text;
    this.#say(text, out);
    return "";
  }

  #say(markdown: string, out: string[]) {
    const text = cleanForSpeech(markdown);
    // Rules, rows of tables and the like have nothing to say.
    if (!/[\p{L}\p{N}]/u.test(text) || this.#spoken >= MAX_SPOKEN) return;
    this.#spoken += text.length;
    out.push(text);
  }
}

/** Says what was prepared, until it ends or is interrupted. */
export type Utterance = (signal: AbortSignal) => Promise<void>;

/** How many sentences are prepared at once, ahead of the one being said. */
const AHEAD = 2;

/** Says one sentence after the other, and prepares the next ones in the meantime. */
export class SpeechQueue {
  #waiting: { text: string; ready?: Promise<Utterance> }[] = [];
  #abort = new AbortController();
  #prepare: (text: string, signal: AbortSignal) => Promise<Utterance>;
  #onEnd: (error?: Error) => void;
  #running = false;
  #closed = false;
  #ended = false;

  /** `onEnd` is called once, after the last sentence or an error, but not after `cancel`. */
  constructor(
    prepare: (text: string, signal: AbortSignal) => Promise<Utterance>,
    onEnd: (error?: Error) => void,
  ) {
    this.#prepare = prepare;
    this.#onEnd = onEnd;
  }

  add(text: string) {
    if (this.#closed || this.#abort.signal.aborted) return;
    this.#waiting.push({ text });
    void this.#run();
  }

  /** Nothing more will be added. */
  close() {
    this.#closed = true;
    void this.#run();
  }

  /** Stops at once, and drops everything that was still to be said. */
  cancel() {
    this.#waiting = [];
    this.#abort.abort();
  }

  #prefetch() {
    const { signal } = this.#abort;
    for (const item of this.#waiting.slice(0, AHEAD)) {
      if (item.ready) continue;
      item.ready = this.#prepare(item.text, signal);
      // Reported when it is its turn.
      item.ready.catch(() => {});
    }
  }

  async #run() {
    const { signal } = this.#abort;
    if (signal.aborted) return;
    this.#prefetch();
    if (this.#running) return;
    this.#running = true;
    try {
      while (this.#waiting.length > 0) {
        const say = await this.#waiting[0]!.ready!;
        if (signal.aborted) return;
        this.#waiting.shift();
        this.#prefetch();
        await say(signal);
        if (signal.aborted) return;
      }
    } catch (error) {
      if (signal.aborted) return;
      this.cancel();
      this.#end(error as Error);
      return;
    } finally {
      this.#running = false;
    }
    if (this.#closed) this.#end();
  }

  #end(error?: Error) {
    if (this.#ended) return;
    this.#ended = true;
    this.#onEnd(error);
  }
}
