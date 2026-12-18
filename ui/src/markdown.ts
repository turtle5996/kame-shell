/**
 * The Markdown that AIs write, as plain data; `components/Markdown.tsx` draws
 * it. An unfinished text, as it streams in, must never throw.
 */

export type Inline =
  | { kind: "text" | "code"; text: string }
  | { kind: "strong" | "em" | "strike"; children: Inline[] }
  | { kind: "link"; href: string; children: Inline[] }
  /** An image on the server, shown in place. */
  | { kind: "image"; path: string; alt: string }
  /** Any other file on the server; `page` when it is HTML. */
  | { kind: "file"; path: string; page: boolean; children: Inline[] };

export type Align = "left" | "center" | "right" | undefined;

export interface ListItem {
  /** Only for task lists. */
  checked?: boolean;
  blocks: Block[];
}

export type Block =
  | { kind: "paragraph"; children: Inline[] }
  | { kind: "heading"; level: number; children: Inline[] }
  | { kind: "code"; lang: string; text: string }
  | { kind: "quote"; blocks: Block[] }
  | { kind: "list"; ordered: boolean; start: number; items: ListItem[] }
  | { kind: "table"; align: Align[]; head: Inline[][]; rows: Inline[][][] }
  | { kind: "visual"; path: string; title: string; image: boolean }
  | { kind: "rule" };

/** Deeper nesting is left as text, so no message can exhaust the stack. */
const MAX_DEPTH = 12;

export const isImagePath = (path: string) => /\.(svg|png|jpe?g|webp|gif)$/i.test(path);
export const isPagePath = (path: string) => /\.html?$/i.test(path);

function decode(text: string): string {
  try {
    return decodeURIComponent(text);
  } catch {
    return text; // a bare "%" in a file name
  }
}

/** The path a `file://` URL or an absolute path stands for; null for anything else. */
export function localPath(target: string): string | null {
  if (/^file:\/\//i.test(target)) {
    const path = decode(target.replace(/^file:\/\/(localhost(?=\/))?/i, "").replace(/[?#].*$/, ""));
    return /^\/[a-z]:/i.test(path) ? path.slice(1) : path || null;
  }
  return /^(\/(?!\/)|[a-z]:[\\/])/i.test(target) ? decode(target) : null;
}

const fileName = (path: string) => path.split(/[\\/]/).pop() || path;

/** Reads a line such as `::kame-visual{file="/tmp/a.html" title="A"}`. */
export function parseVisual(line: string): { path: string; title: string } | null {
  const body = /^\s*::kame-visual\{(.*)\}\s*$/.exec(line)?.[1];
  if (body === undefined) return null;
  const attributes = new Map<string, string>();
  for (const [, name, double, single] of body.matchAll(/([\w-]+)\s*=\s*(?:"([^"]*)"|'([^']*)')/g)) {
    attributes.set(name!, double ?? single ?? "");
  }
  const file = attributes.get("file")?.trim();
  if (!file) return null;
  const path = /^file:/i.test(file) ? localPath(file) : file;
  return path ? { path, title: attributes.get("title")?.trim() || fileName(path) } : null;
}

// ---- Inline ----

const isSpace = (char: string | undefined) => char === undefined || /\s/.test(char);
const isWord = (char: string | undefined) => char !== undefined && /[\p{L}\p{N}]/u.test(char);

function runLength(text: string, at: number): number {
  let end = at + 1;
  while (text[end] === text[at]) end++;
  return end - at;
}

/** Where the code span that opens at `at` closes; -1 when it never does. */
function codeEnd(text: string, at: number, ticks: number): number {
  for (let i = text.indexOf("`", at + ticks); i !== -1; i = text.indexOf("`", i)) {
    const run = runLength(text, i);
    if (run === ticks) return i;
    i += run;
  }
  return -1;
}

/** Steps over an escaped character or a code span at `i`, else returns `i`. */
function skipOpaque(text: string, i: number): number {
  if (text[i] === "\\") return i + 2;
  if (text[i] !== "`") return i;
  const ticks = runLength(text, i);
  const end = codeEnd(text, i, ticks);
  return end === -1 ? i + ticks : end + ticks;
}

/** Where emphasis opened by `mark` just before `from` closes, or -1. */
function emphasisEnd(text: string, from: number, mark: string): number {
  for (let i = from; i < text.length; ) {
    const next = skipOpaque(text, i);
    if (next !== i) {
      i = next;
      continue;
    }
    if (text[i] !== mark[0]) {
      i++;
      continue;
    }
    const run = runLength(text, i);
    // `**a *b***`: the inner emphasis closes first.
    const at = mark.length === 2 ? i + run - 2 : i + run - 1;
    const fits = mark.length === 2 ? run >= 2 : run % 2 === 1;
    const closes = !isSpace(text[i - 1]) && (mark[0] !== "_" || !isWord(text[i + run]));
    if (fits && closes && at > from) return at;
    i += run;
  }
  return -1;
}

/** Reads `[label](target "title")` from its `[`. */
function readLink(text: string, at: number) {
  let depth = 0;
  let i = at;
  while (i < text.length) {
    const next = skipOpaque(text, i);
    if (next !== i) {
      i = next;
      continue;
    }
    if (text[i] === "[") depth++;
    else if (text[i] === "]" && --depth === 0) break;
    i++;
  }
  if (text[i] !== "]" || text[i + 1] !== "(") return null;
  const label = text.slice(at + 1, i);
  const start = i + 2;

  if (text[start] === "<") {
    const bracket = text.indexOf(">", start);
    const close = bracket === -1 ? -1 : text.indexOf(")", bracket);
    return close === -1 ? null : { label, target: text.slice(start + 1, bracket), end: close + 1 };
  }
  depth = 1;
  for (i = start; i < text.length && text[i] !== "\n"; i++) {
    if (text[i] === "(") depth++;
    else if (text[i] === ")" && --depth === 0) break;
  }
  if (depth !== 0) return null;
  const target = text
    .slice(start, i)
    .trim()
    .replace(/\s+("[^"]*"|'[^']*')$/, "");
  // AIs often leave the spaces in a path as they are.
  if (!target || (/\s/.test(target) && localPath(target) === null)) return null;
  return { label, target, end: i + 1 };
}

/** The text without its markup. */
export const plainText = (nodes: Inline[]): string =>
  nodes
    .map((n) => ("text" in n ? n.text : n.kind === "image" ? n.alt : plainText(n.children)))
    .join("");

function linkNode(label: string, target: string, isImage: boolean, depth: number): Inline[] {
  const children = parseInline(label || target, depth + 1, true);
  const path = localPath(target);
  if (path !== null) {
    if (isImagePath(path)) {
      return [{ kind: "image", path, alt: plainText(children) && label ? plainText(children) : fileName(path) }];
    }
    return [{ kind: "file", path, page: isPagePath(path), children }];
  }
  // An image elsewhere stays a link: loading it would tell its server about this chat.
  if (/^(https?:\/\/|mailto:)/i.test(target)) return [{ kind: "link", href: target, children }];
  // `javascript:` and the like are not followed.
  return isImage ? [{ kind: "text", text: label }] : children;
}

export function parseInline(text: string, depth = 0, inLink = false): Inline[] {
  const nodes: Inline[] = [];
  if (depth > MAX_DEPTH) return [{ kind: "text", text }];
  let plain = "";
  const push = (...found: Inline[]) => {
    if (plain) nodes.push({ kind: "text", text: plain });
    plain = "";
    nodes.push(...found);
  };

  let i = 0;
  while (i < text.length) {
    const char = text[i]!;
    if (char === "\\" && /[!-/:-@[-`{-~]/.test(text[i + 1] ?? "")) {
      plain += text[i + 1];
      i += 2;
      continue;
    }
    if (char === "`") {
      const ticks = runLength(text, i);
      const end = codeEnd(text, i, ticks);
      if (end === -1) {
        plain += "`".repeat(ticks);
        i += ticks;
      } else {
        const code = text.slice(i + ticks, end);
        // `` `a` ``: the spaces only keep the backticks apart.
        push({ kind: "code", text: /^ .*\S.* $/s.test(code) ? code.slice(1, -1) : code });
        i = end + ticks;
      }
      continue;
    }
    const isImage = char === "!" && text[i + 1] === "[";
    if (isImage || (char === "[" && !inLink)) {
      const link = readLink(text, isImage ? i + 1 : i);
      if (link) {
        push(...linkNode(link.label, link.target, isImage, depth));
        i = link.end;
        continue;
      }
    }
    if (char === "*" || char === "_" || char === "~") {
      const run = runLength(text, i);
      const mark = run >= 2 ? char + char : char;
      const opens =
        !isSpace(text[i + run]) && (char !== "_" || !isWord(text[i - 1])) && mark !== "~";
      const end = opens ? emphasisEnd(text, i + mark.length, mark) : -1;
      if (end !== -1) {
        const kind = char === "~" ? "strike" : mark.length === 2 ? "strong" : "em";
        push({ kind, children: parseInline(text.slice(i + mark.length, end), depth + 1, inLink) });
        i = end + mark.length;
      } else {
        plain += text.slice(i, i + run);
        i += run;
      }
      continue;
    }
    if (char === "h" && !inLink && !isWord(text[i - 1])) {
      // ASCII only: Korean particles follow a URL without a space.
      let url = /^https?:\/\/[!#-&(-;=?-[\]_a-z~]+/i.exec(text.slice(i, i + 2048))?.[0];
      if (url) {
        url = url.replace(/[.,;:!?*_~]+$/, "");
        while (/[)\]]$/.test(url) && !/[([]/.test(url)) url = url.slice(0, -1);
        push({ kind: "link", href: url, children: [{ kind: "text", text: url }] });
        i += url.length;
        continue;
      }
    }
    const lineBreak = char === "<" && /^<br\s*\/?>/i.exec(text.slice(i, i + 8));
    if (lineBreak) {
      plain += "\n";
      i += lineBreak[0].length;
      continue;
    }
    plain += char;
    i++;
  }
  push();
  return nodes;
}

// ---- Blocks ----

const FENCE = /^( *)(`{3,}|~{3,})\s*([^`]*)$/;
const HEADING = /^ {0,3}(#{1,6})\s+(.*)$/;
const RULE = /^ {0,3}([-*_])(?:\s*\1){2,}\s*$/;
const QUOTE = /^ {0,3}> ?/;
const ITEM = /^( *)([-*+]|\d{1,9}[.)])( +)(.*)$/;

const indentOf = (line: string) => line.length - line.trimStart().length;

/** The cells of a table row. A pipe inside a cell is written `\|`. */
export function splitRow(line: string): string[] {
  const cells = line
    .trim()
    .replace(/^\|/, "")
    .split(/(?<!\\)\|/);
  if (cells.length > 1 && !cells.at(-1)!.trim()) cells.pop();
  return cells.map((cell) => cell.trim().replaceAll("\\|", "|"));
}

/** The alignments when a table starts with these two lines. */
function tableAligns(head: string, divider: string | undefined): Align[] | null {
  if (!head.includes("|") || !divider?.includes("-")) return null;
  const marks = splitRow(divider);
  if (!marks.every((m) => /^:?-+:?$/.test(m)) || marks.length !== splitRow(head).length) return null;
  return marks.map((m) =>
    m.endsWith(":") ? (m.startsWith(":") ? "center" : "right") : m.startsWith(":") ? "left" : undefined,
  );
}

/** Whether a line starts something else than more of the paragraph before it. */
function interrupts(line: string, next: string | undefined): boolean {
  const marker = ITEM.exec(line)?.[2];
  return (
    FENCE.test(line) ||
    HEADING.test(line) ||
    RULE.test(line) ||
    QUOTE.test(line) ||
    // "2026. 12" within a text is no list.
    (marker !== undefined && (!/^\d/.test(marker) || parseInt(marker) === 1)) ||
    parseVisual(line) !== null ||
    tableAligns(line, next) !== null
  );
}

function pagesIn(nodes: Inline[]): { path: string; title: string }[] {
  return nodes.flatMap((node) => {
    if (node.kind === "file") {
      return node.page ? [{ path: node.path, title: plainText(node.children) }] : [];
    }
    return "children" in node ? pagesIn(node.children) : [];
  });
}

export function parseMarkdown(source: string): Block[] {
  const lines = source
    .replace(/\r\n?/g, "\n")
    .split("\n")
    .map((line) => line.replace(/^[ \t]+/, (space) => space.replaceAll("\t", "    ")));
  return parseBlocks(lines, 0, new Set());
}

/** `shown`: pages that are on display already. Each runs only once per message. */
function parseBlocks(lines: string[], depth: number, shown: Set<string>): Block[] {
  if (depth > MAX_DEPTH) {
    return [{ kind: "paragraph", children: [{ kind: "text", text: lines.join("\n") }] }];
  }
  const blocks: Block[] = [];
  const show = (path: string, title: string) => {
    if (shown.has(path)) return;
    shown.add(path);
    blocks.push({ kind: "visual", path, title, image: isImagePath(path) });
  };
  const showPages = (nodes: Inline[]) => pagesIn(nodes).forEach((p) => show(p.path, p.title));

  let i = 0;
  while (i < lines.length) {
    const line = lines[i]!;
    if (!line.trim()) {
      i++;
      continue;
    }

    const fence = FENCE.exec(line);
    if (fence) {
      const [, indent, mark, info] = fence;
      const closing = new RegExp(`^ *\\${mark![0]}{${mark!.length},}\\s*$`);
      const body: string[] = [];
      for (i++; i < lines.length && !closing.test(lines[i]!); i++) {
        body.push(lines[i]!.slice(Math.min(indent!.length, indentOf(lines[i]!))));
      }
      i++;
      blocks.push({ kind: "code", lang: info!.trim().split(/\s/)[0]!, text: body.join("\n") });
      continue;
    }

    const heading = HEADING.exec(line);
    if (heading) {
      const children = parseInline(heading[2]!.trim().replace(/(^|\s+)#+$/, ""));
      blocks.push({ kind: "heading", level: heading[1]!.length, children });
      showPages(children);
      i++;
      continue;
    }

    if (RULE.test(line)) {
      blocks.push({ kind: "rule" });
      i++;
      continue;
    }

    const visual = parseVisual(line);
    if (visual) {
      show(visual.path, visual.title);
      i++;
      continue;
    }

    if (QUOTE.test(line)) {
      const body: string[] = [];
      for (; i < lines.length && QUOTE.test(lines[i]!); i++) body.push(lines[i]!.replace(QUOTE, ""));
      blocks.push({ kind: "quote", blocks: parseBlocks(body, depth + 1, shown) });
      continue;
    }

    const first = ITEM.exec(line);
    if (first) {
      const base = first[1]!.length;
      const ordered = /^\d/.test(first[2]!);
      const items: ListItem[] = [];
      while (i < lines.length) {
        const item = ITEM.exec(lines[i]!);
        if (!item || /^\d/.test(item[2]!) !== ordered || RULE.test(lines[i]!)) break;
        // A deeper item was taken by the one before it.
        if (item[1]!.length < base && items.length > 0) break;
        const own = item[1]!.length;
        const width = own + item[2]!.length + Math.min(item[3]!.length, 4);
        const task = /^\[([ xX])\] +/.exec(item[4]!);
        const body = [task ? item[4]!.slice(task[0].length) : item[4]!];
        for (i++; i < lines.length; i++) {
          const next = lines[i]!;
          const indent = indentOf(next);
          if (!next.trim()) {
            // A gap belongs to the item only when more of it follows.
            let after = i + 1;
            while (after < lines.length && !lines[after]!.trim()) after++;
            if (after === lines.length || indentOf(lines[after]!) < own + 2) break;
            body.push("");
          } else if (indent >= own + 2) {
            body.push(next.slice(Math.min(indent, width)));
          } else if (body.at(-1) && !ITEM.test(next) && !interrupts(next, lines[i + 1])) {
            body.push(next.trimStart());
          } else break;
        }
        items.push({
          ...(task && { checked: task[1] !== " " }),
          blocks: parseBlocks(body, depth + 1, shown),
        });
        // Gaps between two items do not end the list.
        let after = i;
        while (after < lines.length && !lines[after]!.trim()) after++;
        if (after < lines.length && ITEM.test(lines[after]!)) i = after;
      }
      blocks.push({ kind: "list", ordered, start: parseInt(first[2]!) || (ordered ? 0 : 1), items });
      continue;
    }

    const align = tableAligns(line, lines[i + 1]);
    if (align) {
      const head = splitRow(line).map((cell) => parseInline(cell));
      const rows: Inline[][][] = [];
      for (i += 2; i < lines.length && lines[i]!.includes("|"); i++) {
        const cells = splitRow(lines[i]!);
        rows.push(align.map((_, column) => parseInline(cells[column] ?? "")));
      }
      blocks.push({ kind: "table", align, head, rows });
      [head, ...rows].flat().forEach(showPages);
      continue;
    }

    const start = i++;
    while (i < lines.length && lines[i]!.trim() && !interrupts(lines[i]!, lines[i + 1])) i++;
    const children = parseInline(lines.slice(start, i).join("\n"));
    blocks.push({ kind: "paragraph", children });
    showPages(children);
  }
  return blocks;
}
