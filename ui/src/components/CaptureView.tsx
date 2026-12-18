import { useEffect, useRef, useState, type KeyboardEvent, type MouseEvent, type WheelEvent } from "react";
import { toPagePoint, type Point } from "../browserPage";
import type { Browser } from "../useBrowser";

/** Scrolling is sent once the wheel has been still for this long. */
const SCROLL_DELAY = 150;
/** Keys that go to the page while its picture has the focus. Tab and Escape keep their use in this window. */
const PAGE_KEYS = new Set([
  "Enter",
  "Backspace",
  "Delete",
  "ArrowUp",
  "ArrowDown",
  "ArrowLeft",
  "ArrowRight",
  "Home",
  "End",
  "PageUp",
  "PageDown",
]);
const BUTTONS = [
  ["Enter", "Enter"],
  ["Backspace", "⌫"],
  ["Tab", "Tab"],
  ["Escape", "Esc"],
] as const;

/** The picture of the AI's page. Clicks, scrolling and keys on it go to the page. */
export function CaptureView({ browser, shot }: { browser: Browser; shot: string }) {
  const { state, busy, clickAt, scroll, press } = browser;
  const image = useRef<HTMLImageElement>(null);
  const wheel = useRef<{ at: Point; x: number; y: number } | null>(null);
  const timer = useRef(0);
  const [text, setText] = useState("");

  useEffect(() => () => clearTimeout(timer.current), []);

  /** The picture has one pixel for each CSS pixel of the page. */
  const pointOf = (e: MouseEvent): Point => {
    const { naturalWidth: width, naturalHeight: height } = image.current!;
    const box = image.current!.getBoundingClientRect();
    return toPagePoint({ x: e.clientX, y: e.clientY }, box, { width, height });
  };

  const flush = () => {
    clearTimeout(timer.current);
    const turned = wheel.current;
    wheel.current = null;
    if (turned) void scroll(turned.at, Math.round(turned.x), Math.round(turned.y));
  };
  const onWheel = (e: WheelEvent<HTMLImageElement>) => {
    if (!state.active || e.ctrlKey) return; // ctrl: zooming
    const { naturalWidth, naturalHeight, clientWidth } = e.currentTarget;
    if (!clientWidth) return;
    // Lines and pages become pixels, and the page moves as far as the fingers do on its picture.
    const unit =
      e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? naturalHeight : naturalWidth / clientWidth;
    const { x, y } = wheel.current ?? { x: 0, y: 0 };
    wheel.current = { at: pointOf(e), x: x + e.deltaX * unit, y: y + e.deltaY * unit };
    clearTimeout(timer.current);
    timer.current = window.setTimeout(flush, SCROLL_DELAY);
  };

  const onKeyDown = (e: KeyboardEvent) => {
    if (!state.active || e.ctrlKey || e.metaKey || e.altKey || e.nativeEvent.isComposing) return;
    if (PAGE_KEYS.has(e.key)) void press({ key: e.key });
    else if ([...e.key].length === 1) void press({ text: e.key });
    else return;
    e.preventDefault();
  };

  const submit = () => {
    if (!text) return;
    setText("");
    void press({ text });
  };

  return (
    <>
      <div
        tabIndex={0}
        role="group"
        aria-label="AI 브라우저 화면. 클릭, 스크롤, 키 입력이 페이지로 전달됩니다."
        aria-busy={busy}
        onKeyDown={onKeyDown}
        className="relative flex min-h-0 flex-1 items-start justify-center overflow-hidden bg-ink focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-shell"
      >
        <img
          ref={image}
          src={shot}
          alt={`AI 브라우저 화면: ${state.title || state.url}`}
          draggable={false}
          onClick={(e) => {
            if (!state.active) return;
            flush(); // what was scrolled before comes first
            void clickAt(pointOf(e));
          }}
          onWheel={onWheel}
          className={`block max-h-full max-w-full ${state.active ? "cursor-pointer" : "opacity-60"}`}
        />
        {busy && (
          <span
            role="status"
            className="pointer-events-none absolute right-2 bottom-2 rounded-full bg-panel/90 px-2 py-0.5 text-xs text-muted"
          >
            갱신 중…
          </span>
        )}
      </div>
      <div className="flex items-center gap-1 border-t border-line p-2">
        <input
          value={text}
          disabled={!state.active}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            // keyCode 229: WebKit ends composition before this key arrives.
            if (e.nativeEvent.isComposing || e.keyCode === 229) return;
            if (e.key === "Enter") {
              e.preventDefault();
              if (text) submit();
              else void press({ key: "Enter" });
            } else if (e.key === "Backspace" && !text) {
              e.preventDefault();
              void press({ key: "Backspace" });
            }
          }}
          aria-label="페이지에 입력할 텍스트"
          placeholder="페이지에서 입력란을 클릭한 뒤 텍스트 입력"
          title="Enter로 텍스트를 보냅니다. 비어 있으면 Enter와 Backspace 키가 페이지로 전달됩니다."
          spellCheck={false}
          autoCapitalize="off"
          autoComplete="off"
          className="min-w-0 flex-1 rounded-md border border-line bg-ink px-2 py-1 text-xs disabled:opacity-40"
        />
        <button type="button" disabled={!state.active || !text} onClick={submit} className={KEY}>
          입력
        </button>
        {BUTTONS.map(([key, label]) => (
          <button
            key={key}
            type="button"
            disabled={!state.active}
            aria-label={`${key} 키 보내기`}
            title={`${key} 키 보내기`}
            onClick={() => void press({ key })}
            className={KEY}
          >
            {label}
          </button>
        ))}
      </div>
    </>
  );
}

const KEY =
  "shrink-0 rounded-md border border-line px-1.5 py-1 text-xs text-muted hover:bg-raised hover:text-text disabled:opacity-40";
