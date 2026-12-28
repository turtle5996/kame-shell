import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ClipboardEvent,
  type DragEvent,
  type KeyboardEvent,
  type MouseEvent,
  type RefObject,
} from "react";
import {
  DraftHistory,
  mentionedKeys,
  movePill,
  moveRange,
  nudgePill,
  numberImages,
  PILL_LENGTH,
  pillOf,
  replaceRange,
  restoreDraft,
  serializeDraft,
  splitDraft,
  withoutPills,
  type Edit,
} from "./imagePills";
import { KAME_FILE, type PendingFile } from "./useAttachments";

const PILL = "[data-pill]";
const HINT = "끌거나, 클릭한 뒤 옮길 곳을 클릭하면 이동 · 더블클릭하면 크게 보기";

function createPill(key: number): HTMLElement {
  const pill = document.createElement("span");
  pill.className = "image-pill";
  pill.contentEditable = "false";
  pill.draggable = true;
  pill.dataset.pill = String(key);
  pill.title = HINT;
  return pill;
}

/** The draft that some content of the input stands for. */
function readNodes(root: Node): string {
  let text = "";
  /** A block ended, so whatever follows it is on a new line. */
  let ended = false;
  const add = (more: string) => {
    if (ended && !text.endsWith("\n")) text += "\n";
    ended = false;
    text += more;
  };
  const visit = (node: Node) => {
    if (node instanceof Text) {
      if (node.data) add(withoutPills(node.data));
    } else if (node instanceof HTMLElement && node.dataset.pill) {
      add(pillOf(Number(node.dataset.pill)));
    } else if (node instanceof HTMLBRElement) {
      add("\n");
    } else {
      const block = node instanceof HTMLDivElement || node instanceof HTMLParagraphElement;
      if (block && text) ended = true;
      node.childNodes.forEach(visit);
      if (block) ended = true;
    }
  };
  root.childNodes.forEach(visit);
  return text;
}

/** The last line break only gives the line before it its height. */
const readInput = (input: HTMLElement) => readNodes(input).replace(/\n$/, "");

/** How much of the draft comes before a place in the input. */
function offsetOf(input: HTMLElement, node: Node, offset: number): number {
  const before = document.createRange();
  before.selectNodeContents(input);
  before.setEnd(node, offset);
  return Math.min(readNodes(before.cloneContents()).length, readInput(input).length);
}

function pillOffset(input: HTMLElement, pill: Element): number {
  const before = document.createRange();
  before.selectNodeContents(input);
  before.setEndBefore(pill);
  return readNodes(before.cloneContents()).length;
}

function offsetAtPoint(input: HTMLElement, x: number, y: number): number {
  const pill = document.elementFromPoint(x, y)?.closest(PILL);
  if (pill && input.contains(pill)) {
    const { left, width } = pill.getBoundingClientRect();
    return pillOffset(input, pill) + (x < left + width / 2 ? 0 : PILL_LENGTH);
  }
  // WebKit only knows the older of the two.
  const position = document.caretPositionFromPoint?.(x, y);
  const range = position ? undefined : document.caretRangeFromPoint?.(x, y);
  const node = position?.offsetNode ?? range?.startContainer;
  if (!node || !input.contains(node)) return readInput(input).length;
  return offsetOf(input, node, position?.offset ?? range!.startOffset);
}

/** A place in an input that `write` has just filled, which makes it flat. */
function placeAt(input: HTMLElement, offset: number): [Node, number] {
  let left = offset;
  for (const [i, node] of [...input.childNodes].entries()) {
    if (node instanceof Text) {
      if (left <= node.length) return [node, left];
      left -= node.length;
    } else {
      if (left <= 0) return [input, i];
      left -= PILL_LENGTH;
    }
  }
  return [input, input.childNodes.length];
}

function selectionIn(input: HTMLElement): Range | undefined {
  const selection = getSelection();
  if (document.activeElement !== input || !selection?.rangeCount) return undefined;
  const range = selection.getRangeAt(0);
  return input.contains(range.commonAncestorContainer) ? range : undefined;
}

/** Scrolls nothing but the input itself. */
function reveal(input: HTMLElement, offset: number, length: number) {
  if (offset >= length) {
    input.scrollTop = input.scrollHeight;
    return;
  }
  const next = document.createRange();
  next.setStart(...placeAt(input, offset));
  next.setEnd(...placeAt(input, offset + 1));
  const at = next.getBoundingClientRect();
  const box = input.getBoundingClientRect();
  if (at.height === 0) return;
  if (at.top < box.top) input.scrollTop -= box.top - at.top + 8;
  else if (at.bottom > box.bottom) input.scrollTop += at.bottom - box.bottom + 8;
}

interface WriteOptions {
  focus?: boolean;
  /** Marks the mention before the cursor as the one to move. */
  select?: boolean;
}

/**
 * The text of a message being written, with images mentioned in it as pills.
 * The browser edits the input itself, which is what keeps input methods such
 * as Korean working; the draft is read back from it. Everything the browser
 * would not get right is done on the draft and written into the input.
 */
/** Unsent drafts by chat, for as long as the app runs. */
const MAX_KEPT_DRAFTS = 500;
const keptDrafts = new Map<string, string>();

export function useDraft(
  inputRef: RefObject<HTMLDivElement | null>,
  files: PendingFile[],
  onOpenImage: (key: number) => void,
  keepAs?: string,
) {
  const [draft, setDraft] = useState("");
  // What was being written survives leaving the chat; its images do not.
  useEffect(() => {
    if (!keepAs) return;
    const kept = keptDrafts.get(keepAs);
    if (kept) write({ text: kept, cursor: kept.length });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [keepAs]);
  useEffect(() => {
    if (!keepAs) return;
    const text = withoutPills(draft);
    if (text.trim()) {
      keptDrafts.delete(keepAs);
      if (keptDrafts.size >= MAX_KEPT_DRAFTS) {
        const oldest = keptDrafts.keys().next().value;
        if (oldest !== undefined) keptDrafts.delete(oldest);
      }
      keptDrafts.set(keepAs, text);
    } else keptDrafts.delete(keepAs);
  }, [keepAs, draft]);
  const numbers = useMemo(() => numberImages(files), [files]);
  const mentioned = useMemo(() => mentionedKeys(draft), [draft]);
  const history = useRef(new DraftHistory());
  /** Where the cursor was last; the browser keeps it in step with the text. */
  const caret = useRef<Range | null>(null);
  const composing = useRef(false);
  /** Edits that came while an input method was at work, which they would break off. */
  const queued = useRef<(() => void)[]>([]);
  /** The part of the draft being dragged. */
  const dragged = useRef<{ start: number; end: number; pill: boolean } | null>(null);
  /** Focus by pointer puts the cursor where it was pressed. */
  const pressed = useRef(false);

  const write = ({ text, cursor }: Edit, { focus, select }: WriteOptions = {}) => {
    const input = inputRef.current;
    if (!input) return;
    const nodes: Node[] = splitDraft(text).map((part) =>
      typeof part === "string" ? document.createTextNode(part) : createPill(part),
    );
    if (text.endsWith("\n")) nodes.push(document.createElement("br"));
    input.replaceChildren(...nodes);
    const range = document.createRange();
    range.setStart(...placeAt(input, cursor));
    caret.current = range;
    if (focus) input.focus({ preventScroll: true });
    if (document.activeElement === input) getSelection()?.setBaseAndExtent(range.startContainer, range.startOffset, range.startContainer, range.startOffset);
    if (select) {
      const pill = [...input.querySelectorAll<HTMLElement>(PILL)].find(
        (p) => pillOffset(input, p) === cursor - PILL_LENGTH,
      );
      if (pill) pill.dataset.selected = "true";
    }
    reveal(input, cursor, text.length);
    setDraft(text);
  };

  const range = (input: HTMLElement) => {
    const at = selectionIn(input) ?? caret.current;
    if (!at) return [0, 0] as const;
    return [offsetOf(input, at.startContainer, at.startOffset), offsetOf(input, at.endContainer, at.endOffset)] as const;
  };

  /** Changes the draft around the selection, as soon as no input method is at work. */
  const edit = (change: (draft: string, start: number, end: number) => Edit, options?: WriteOptions) => {
    const run = () => {
      const input = inputRef.current;
      if (!input) return;
      const [start, end] = range(input);
      const next = change(readInput(input), start, end);
      history.current.record(next);
      write(next, options);
    };
    if (composing.current) queued.current.push(run);
    else run();
  };

  const clear = () => {
    history.current = new DraftHistory();
    queued.current = [];
    write({ text: "", cursor: 0 });
  };

  const travel = (direction: -1 | 1) => {
    const step = history.current.go(direction);
    if (step) write(step);
  };

  // The browser's own undo and styles such as bold; React has no such event.
  useEffect(() => {
    const input = inputRef.current!;
    const onBeforeInput = (e: InputEvent) => {
      if (/^(format|history)/.test(e.inputType)) e.preventDefault();
      if (composing.current) return;
      if (e.inputType === "historyUndo") travel(-1);
      if (e.inputType === "historyRedo") travel(1);
    };
    const onSelection = () => {
      const selected = selectionIn(input);
      if (selected) caret.current = selected.cloneRange();
    };
    input.addEventListener("beforeinput", onBeforeInput);
    document.addEventListener("selectionchange", onSelection);
    return () => {
      input.removeEventListener("beforeinput", onBeforeInput);
      document.removeEventListener("selectionchange", onSelection);
    };
    // Both work with refs only.
  }, []);

  // Mentions follow the order of the images, and go when their image does.
  useLayoutEffect(() => {
    const input = inputRef.current!;
    let gone = false;
    for (const pill of input.querySelectorAll<HTMLElement>(PILL)) {
      const number = numbers.get(Number(pill.dataset.pill));
      const label = `이미지 #${number}`;
      if (number === undefined) {
        // Along with the space that set it apart, unless that is being typed in.
        const { previousSibling: before, nextSibling: after } = pill;
        const apart = !before || (before instanceof Text && /(^|\s)$/.test(before.data));
        if (apart && after instanceof Text && after.data.startsWith(" ") && !composing.current) after.deleteData(0, 1);
        pill.remove();
        gone = true;
      } else if (pill.textContent !== label) pill.textContent = label;
    }
    if (gone) setDraft(readInput(input));
  }, [draft, numbers, inputRef]);

  const selected = () => inputRef.current?.querySelector<HTMLElement>(`${PILL}[data-selected]`);
  const deselect = () => {
    const pill = selected();
    if (pill) delete pill.dataset.selected;
  };
  const pillAt = (target: EventTarget) => (target as Element).closest?.<HTMLElement>(PILL);

  /** Returns whether the key was for the selected mention, or an undo. */
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): boolean => {
    const input = e.currentTarget;
    const command = e.metaKey || e.ctrlKey;
    if (command && !e.altKey && (e.code === "KeyZ" || (e.code === "KeyY" && e.ctrlKey))) {
      e.preventDefault();
      travel(e.code === "KeyY" || e.shiftKey ? 1 : -1);
      return true;
    }
    if (e.key === "Enter" && e.shiftKey) {
      e.preventDefault();
      edit((text, start, end) => replaceRange(text, start, end, "\n"));
      return true;
    }
    const pill = selected();
    if (!pill || ["Shift", "Control", "Alt", "Meta"].includes(e.key)) return false;
    const at = pillOffset(input, pill);
    const arrow = e.key === "ArrowLeft" ? -1 : e.key === "ArrowRight" ? 1 : undefined;
    if (arrow && !command && !e.altKey && !e.shiftKey) {
      edit((text) => nudgePill(text, at, arrow), { select: true });
    } else if (e.key === "Backspace" || e.key === "Delete") {
      edit((text) => replaceRange(text, at, at + PILL_LENGTH, ""));
    } else {
      deselect();
      if (e.key !== "Escape") return false;
    }
    e.preventDefault();
    return true;
  };

  const props = {
    onInput: () => {
      const input = inputRef.current!;
      const text = readInput(input);
      deselect();
      history.current.record({ text, cursor: range(input)[1] }, true);
      setDraft(text);
    },
    onCompositionStart: () => {
      composing.current = true;
    },
    onCompositionEnd: () => {
      composing.current = false;
      // The input method is only done with the input after this event.
      setTimeout(() => {
        if (!composing.current) queued.current.splice(0).forEach((run) => run());
      });
    },
    onPointerDown: () => {
      pressed.current = true;
    },
    onPointerUp: () => {
      pressed.current = false;
    },
    onPointerCancel: () => {
      pressed.current = false;
    },
    onFocus: () => {
      const at = caret.current;
      if (pressed.current || !at) return;
      getSelection()?.setBaseAndExtent(at.startContainer, at.startOffset, at.endContainer, at.endOffset);
    },
    onBlur: deselect,
    onClick: (e: MouseEvent<HTMLDivElement>) => {
      const input = e.currentTarget;
      const pill = pillAt(e.target);
      const moving = selected();
      if (pill) {
        deselect();
        input.focus({ preventScroll: true });
        getSelection()?.collapse(pill.parentNode, [...pill.parentNode!.childNodes].indexOf(pill) + 1);
        pill.dataset.selected = "true";
      } else if (moving) {
        const at = pillOffset(input, moving);
        deselect();
        // A stretch of text was selected instead of a place.
        if (!getSelection()?.isCollapsed) return;
        const to = offsetAtPoint(input, e.clientX, e.clientY);
        edit((text) => movePill(text, at, to));
      }
    },
    onDoubleClick: (e: MouseEvent<HTMLDivElement>) => {
      const pill = pillAt(e.target);
      if (!pill) return;
      deselect();
      onOpenImage(Number(pill.dataset.pill));
    },
    onCopy: (e: ClipboardEvent<HTMLDivElement>) => copy(e, false),
    onCut: (e: ClipboardEvent<HTMLDivElement>) => copy(e, true),
    onDragStart: (e: DragEvent<HTMLDivElement>) => {
      const input = e.currentTarget;
      const pill = pillAt(e.target);
      let [start, end] = range(input);
      if (pill) {
        start = pillOffset(input, pill);
        end = start + PILL_LENGTH;
        deselect();
      }
      dragged.current = { start, end, pill: Boolean(pill) };
      // As text, so that the browser itself shows where it would land.
      e.dataTransfer.setData("text/plain", serializeDraft(readInput(input).slice(start, end), numbers));
      e.dataTransfer.effectAllowed = "copyMove";
    },
    onDragEnd: () => {
      dragged.current = null;
      pressed.current = false;
    },
    onDrop: (e: DragEvent<HTMLDivElement>) => {
      const { types } = e.dataTransfer;
      // For the conversation around it.
      if (types.includes("Files") || types.includes(KAME_FILE)) return;
      e.preventDefault();
      const from = dragged.current;
      dragged.current = null;
      pressed.current = false;
      const to = offsetAtPoint(e.currentTarget, e.clientX, e.clientY);
      const text = plain(e.dataTransfer);
      if (!from && !text) return;
      edit(
        (draft) =>
          !from
            ? replaceRange(draft, to, to, text)
            : from.pill
              ? movePill(draft, from.start, to)
              : moveRange(draft, from.start, from.end, to),
        { focus: true },
      );
    },
  };

  const plain = (data: DataTransfer) =>
    restoreDraft(data.getData("text/plain").replace(/\r\n?/g, "\n"), numbers);

  const copy = (e: ClipboardEvent<HTMLDivElement>, cut: boolean) => {
    const input = e.currentTarget;
    const [start, end] = range(input);
    e.preventDefault();
    if (start === end) return;
    e.clipboardData.setData("text/plain", serializeDraft(readInput(input).slice(start, end), numbers));
    if (cut) edit((text) => replaceRange(text, start, end, ""));
  };

  const paste = (e: ClipboardEvent) => {
    e.preventDefault();
    const text = plain(e.clipboardData);
    if (text) edit((draft, start, end) => replaceRange(draft, start, end, text));
  };

  /** What is sent for a draft. */
  const serialize = useCallback((text: string) => serializeDraft(text, numbers), [numbers]);

  return { draft, numbers, mentioned, edit, clear, serialize, paste, onKeyDown, props };
}
