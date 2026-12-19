import { useEffect, useRef, useState, type KeyboardEvent, type MouseEvent, type WheelEvent } from "react";
import { keyInput, toPagePoint, type Point } from "../browserPage";
import type { Browser } from "../useBrowser";

/** Scrolling is sent once the wheel has been still for this long. */
const SCROLL_DELAY = 150;

/** The AI's page, as it is drawn. Clicks, scrolling and keys on it go to the page. */
export function PageView({ browser, picture }: { browser: Browser; picture: string }) {
  const { state, busy, input } = browser;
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
    if (turned) input({ scroll: turned.at, deltaX: Math.round(turned.x), deltaY: Math.round(turned.y) });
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
  const click = (e: MouseEvent, button: "left" | "right") => {
    if (!state.active) return;
    flush(); // what was scrolled before comes first
    input({ click: pointOf(e), button });
  };

  const onKeyDown = (e: KeyboardEvent) => {
    if (!state.active || e.nativeEvent.isComposing) return;
    const key = keyInput(e);
    if (!key) return;
    e.preventDefault();
    flush();
    input(key);
  };

  const submit = () => {
    if (!text) return;
    setText("");
    input({ text });
  };

  return (
    <>
      <div
        tabIndex={0}
        role="group"
        aria-label="AI 브라우저 화면. 클릭, 스크롤, 키 입력이 페이지로 전달됩니다."
        aria-busy={busy}
        onKeyDown={onKeyDown}
        onPaste={(e) => {
          const pasted = e.clipboardData.getData("text");
          if (!state.active || !pasted) return;
          e.preventDefault();
          input({ text: pasted });
        }}
        className="relative flex min-h-0 flex-1 items-center justify-center overflow-hidden bg-ink focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-shell"
      >
        <img
          ref={image}
          src={picture}
          alt={`AI 브라우저 화면: ${state.title || state.url}`}
          draggable={false}
          onClick={(e) => click(e, "left")}
          onContextMenu={(e) => {
            e.preventDefault();
            click(e, "right");
          }}
          onWheel={onWheel}
          className={`block max-h-full max-w-full ${state.active ? "cursor-pointer" : "opacity-60"}`}
        />
        {busy && (
          <span
            role="status"
            className="pointer-events-none absolute right-2 bottom-2 rounded-full bg-panel/90 px-2 py-0.5 text-xs text-muted"
          >
            불러오는 중…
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
              else input({ key: "Enter" });
            } else if (e.key === "Backspace" && !text) {
              e.preventDefault();
              input({ key: "Backspace" });
            }
          }}
          aria-label="페이지에 입력할 텍스트"
          placeholder="한글 등 조합 입력은 여기에 쓰고 Enter (화면을 클릭하면 키가 바로 전달됩니다)"
          title="Enter로 텍스트를 보냅니다. 비어 있으면 Enter와 Backspace 키가 페이지로 전달됩니다."
          spellCheck={false}
          autoCapitalize="off"
          autoComplete="off"
          className="min-w-0 flex-1 rounded-md border border-line bg-ink px-2 py-1 text-xs disabled:opacity-40"
        />
        <button
          type="button"
          disabled={!state.active || !text}
          onClick={submit}
          className="shrink-0 rounded-md border border-line px-1.5 py-1 text-xs text-muted hover:bg-raised hover:text-text disabled:opacity-40"
        >
          입력
        </button>
      </div>
    </>
  );
}
