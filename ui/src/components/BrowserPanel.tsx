import { useEffect, useRef, useState, type ReactNode } from "react";
import { isLocalhost, toUrl } from "../browserPage";
import type { BrowserLog, BrowserViewport } from "../types";
import type { Browser, BrowserMode } from "../useBrowser";
import { CaptureView } from "./CaptureView";

const DESKTOP: BrowserViewport = { width: 1280, height: 800, mobile: false };
const MOBILE: BrowserViewport = { width: 390, height: 844, mobile: true };

/** A page of this window's own origin could otherwise reach out of its sandbox. */
const sandboxOf = (url: string) =>
  `allow-scripts allow-forms allow-modals allow-popups allow-downloads${
    new URL(url).origin === window.location.origin ? "" : " allow-same-origin"
  }`;

const TOOL =
  "shrink-0 rounded-md px-2 py-1 text-muted hover:bg-raised hover:text-text disabled:opacity-40 disabled:hover:bg-transparent disabled:hover:text-muted";

/** Web preview for development: the page itself, or what the AI's Chromium sees. */
export function BrowserPanel({ browser, visible }: { browser: Browser; visible: boolean }) {
  const { state, shot, busy, mode, liveUrl } = browser;
  const [draft, setDraft] = useState<string | null>(null);
  const [invalid, setInvalid] = useState(false);
  const [reloads, setReloads] = useState(0);

  const live = mode === "live";
  // The AI may have opened its page in another size than the preview.
  const mobile = !live && state.active && !busy ? (state.mobile ?? browser.mobile) : browser.mobile;
  const viewport = mobile ? MOBILE : DESKTOP;
  const url = live ? liveUrl : state.url;

  // Follows the AI: a new page or a new error is worth a new picture. Compared by
  // value, because taking a picture may itself be announced as an update.
  const { capture } = browser;
  const seen = JSON.stringify([state.active, state.url, state.title, state.error_count]);
  const captured = useRef<string | null>(null);
  const wasBusy = useRef(false);
  useEffect(() => {
    // Whatever changed during our own request was handled by it, even if it failed.
    if (wasBusy.current && !busy) captured.current = seen;
    wasBusy.current = busy;
    if (busy || !visible || live || !state.active || captured.current === seen) return;
    // Pages announce several changes while loading.
    const timer = window.setTimeout(() => void capture(), 400);
    return () => clearTimeout(timer);
  }, [seen, visible, live, busy, state.active, capture]);

  const load = (next: string, inLive: boolean) => {
    if (inLive) {
      browser.setMode("live");
      browser.setLiveUrl(next);
      setReloads((n) => n + 1);
    } else void browser.open(next, viewport);
  };
  const submit = () => {
    const next = toUrl(draft ?? url);
    setInvalid(!next);
    if (!next) return;
    setDraft(null);
    // Other sites refuse to be embedded, so the AI's Chromium shows them. A local
    // page stays in the view that was chosen for it, and returns to the live one otherwise.
    load(next, isLocalhost(next) && (live || (url !== "" && !isLocalhost(url))));
  };
  const changeMode = (next: BrowserMode) => {
    setDraft(null);
    setInvalid(false);
    // The AI's page is left alone; only an idle Chromium opens the previewed one.
    if (next === "capture" && !state.active && liveUrl) return void browser.open(liveUrl, viewport);
    if (next === "live" && !liveUrl && toUrl(state.url)) browser.setLiveUrl(state.url);
    browser.setMode(next);
  };
  const changeViewport = (next: boolean) => {
    if (next === mobile) return;
    browser.setMobile(next);
    // Reopened rather than only captured in that size, or clicks would miss.
    if (!live && state.active) void browser.open(state.url, next ? MOBILE : DESKTOP);
  };
  /** In the live view, the previewed page goes to the AI's Chromium first. */
  const takeShot = () => {
    if (live && liveUrl) void browser.open(liveUrl, viewport);
    else {
      browser.setMode("capture");
      void capture();
    }
  };

  return (
    <section className="flex h-full flex-col" aria-label="웹 미리보기">
      <form
        className="flex items-center gap-1 px-2 pt-2"
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        <input
          value={draft ?? url}
          onChange={(e) => {
            setDraft(e.target.value);
            setInvalid(false);
          }}
          onFocus={(e) => e.target.select()}
          onKeyDown={(e) => {
            // Undo the edit; the next Escape leaves the workspace as usual.
            if (e.key !== "Escape" || draft === null) return;
            e.preventDefault();
            setDraft(null);
            setInvalid(false);
          }}
          aria-label="주소"
          aria-invalid={invalid}
          placeholder="localhost:5173"
          spellCheck={false}
          autoCapitalize="off"
          autoComplete="off"
          className={`min-w-0 flex-1 rounded-md border bg-ink px-2 py-1 font-mono text-xs ${
            invalid ? "border-danger" : "border-line"
          }`}
        />
        <button type="submit" className={TOOL} disabled={!live && busy}>
          이동
        </button>
        <button
          type="button"
          className={TOOL}
          disabled={!url || (!live && busy)}
          onClick={() => {
            setDraft(null);
            setInvalid(false);
            load(url, live);
          }}
        >
          새로고침
        </button>
      </form>
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1 border-b border-line p-2">
        <Toggle
          label="보기 방식"
          value={mode}
          options={[
            ["live", "라이브 뷰", "페이지를 직접 조작합니다"],
            ["capture", "AI 캡처 뷰", "AI의 헤드리스 Chromium이 보는 화면"],
          ]}
          onChange={changeMode}
        />
        <Toggle
          label="화면 크기"
          disabled={!live && busy}
          value={mobile ? "mobile" : "desktop"}
          options={[
            ["desktop", "데스크톱", `${DESKTOP.width}px`],
            ["mobile", `모바일 (${MOBILE.width}px)`, "휴대폰 너비로 표시"],
          ]}
          onChange={(next) => changeViewport(next === "mobile")}
        />
        <div className="ml-auto flex">
          <button
            type="button"
            className={TOOL}
            disabled={busy || !(live ? liveUrl || state.active : state.active)}
            title={live ? "이 페이지를 AI 브라우저에서 열고 캡처" : "AI 브라우저를 지금 캡처"}
            onClick={takeShot}
          >
            캡처
          </button>
          <button
            type="button"
            className={TOOL}
            disabled={busy || !state.active}
            title="AI 브라우저(헤드리스 Chromium) 종료"
            onClick={() => void browser.close()}
          >
            종료
          </button>
        </div>
      </div>

      {invalid && (
        <p role="alert" className="border-b border-line px-3 py-1.5 text-xs text-danger">
          http 또는 https 주소를 입력하세요. 예: localhost:5173
        </p>
      )}
      {browser.error && (
        <p role="alert" className="selectable border-b border-line px-3 py-1.5 text-xs text-danger">
          AI 브라우저 오류: {browser.error}
        </p>
      )}
      {live && liveUrl && !isLocalhost(liveUrl) && (
        // A refused embed cannot be told apart from a loaded page, so this always shows.
        <p className="flex items-center gap-2 border-b border-line px-3 py-1 text-xs text-muted">
          <span className="flex-1">
            화면이 비어 있다면 사이트가 임베드를 막은 것입니다 (X-Frame-Options).
          </span>
          <button
            type="button"
            disabled={busy}
            onClick={() => void browser.open(liveUrl, viewport)}
            className="shrink-0 rounded-md px-2 py-0.5 text-shell hover:bg-raised disabled:opacity-40"
          >
            AI 캡처 뷰로 보기
          </button>
        </p>
      )}

      {live ? (
        liveUrl ? (
          <Stage width={viewport.width}>
            <iframe
              key={`${liveUrl} ${reloads}`}
              src={liveUrl}
              title="라이브 미리보기"
              sandbox={sandboxOf(liveUrl)}
              className="size-full border-0 bg-white"
            />
          </Stage>
        ) : (
          <Empty>개발 서버 주소를 입력하면 여기에 바로 표시됩니다.</Empty>
        )
      ) : shot ? (
        <CaptureView browser={browser} shot={shot} />
      ) : (
        <Empty>
          {busy
            ? "AI 브라우저에서 여는 중…"
            : state.active
              ? "캡처를 누르면 AI가 보는 화면이 표시됩니다."
              : "주소를 입력하면 AI의 Chromium으로 열어 캡처합니다."}
        </Empty>
      )}

      <Console logs={browser.logs} errorCount={state.error_count} />
    </section>
  );
}

const Empty = ({ children }: { children: ReactNode }) => (
  <p className="flex min-h-0 flex-1 items-center justify-center bg-ink px-6 text-center text-muted">
    {children}
  </p>
);

interface ToggleProps<T extends string> {
  label: string;
  value: T;
  disabled?: boolean;
  /** Value, text and tooltip. */
  options: [T, string, string][];
  onChange: (value: T) => void;
}

function Toggle<T extends string>({ label, value, disabled, options, onChange }: ToggleProps<T>) {
  return (
    <div role="group" aria-label={label} className="flex rounded-md border border-line p-0.5">
      {options.map(([option, text, title]) => (
        <button
          key={option}
          type="button"
          title={title}
          aria-pressed={option === value}
          disabled={disabled}
          onClick={() => option !== value && onChange(option)}
          className={`rounded px-2 py-0.5 text-xs ${
            option === value ? "bg-shell-deep/60 text-text" : "text-muted hover:text-text"
          }`}
        >
          {text}
        </button>
      ))}
    </div>
  );
}

/** Lays its content out at least `width` wide and shrinks it to fit the panel. */
function Stage({ width, children }: { width: number; children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  const [box, setBox] = useState({ width: 0, height: 0 });

  useEffect(() => {
    const observer = new ResizeObserver(() => {
      const { clientWidth: width, clientHeight: height } = ref.current!;
      // A hidden tab has no size; keep the page laid out as it was.
      if (width && height) setBox({ width, height });
    });
    observer.observe(ref.current!);
    return () => observer.disconnect();
  }, []);

  const wide = width === MOBILE.width ? width : Math.max(width, box.width);
  const scale = Math.min(1, box.width / wide);
  return (
    <div ref={ref} className="relative min-h-0 flex-1 overflow-hidden bg-ink">
      {scale > 0 && (
        <div
          className="absolute top-0 origin-top-left"
          style={{
            left: (box.width - wide * scale) / 2,
            width: wide,
            height: box.height / scale,
            transform: scale < 1 ? `scale(${scale})` : undefined,
          }}
        >
          {children}
        </div>
      )}
    </div>
  );
}

const LEVELS: Record<BrowserLog["level"], { text: string; color: string }> = {
  error: { text: "오류", color: "text-danger" },
  warning: { text: "경고", color: "text-amber-300" },
  info: { text: "로그", color: "text-muted" },
};
const clock = new Intl.DateTimeFormat("ko", { timeStyle: "medium", hour12: false });

/** Console of the AI's Chromium; a page in the iframe keeps its own to itself. */
function Console({ logs, errorCount }: { logs: BrowserLog[]; errorCount: number }) {
  const [open, setOpen] = useState(false);
  const list = useRef<HTMLUListElement>(null);
  const errors = Math.max(errorCount || 0, logs.filter((log) => log.level === "error").length);

  useEffect(() => {
    if (open) list.current?.scrollTo(0, list.current.scrollHeight);
  }, [open, logs]);

  return (
    <div className="border-t border-line">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
        title="AI 브라우저의 콘솔"
        className="flex w-full items-center gap-3 px-3 py-1.5 text-left text-xs text-muted hover:bg-raised"
      >
        <span className="w-3">{open ? "▾" : "▸"}</span>
        <span>AI 브라우저 콘솔</span>
        <span className="ml-auto tabular-nums">로그 {logs.length}</span>
        <span className={`tabular-nums ${errors ? "font-semibold text-danger" : ""}`}>
          오류 {errors}
        </span>
      </button>
      {open && (
        <ul
          ref={list}
          className="selectable max-h-48 overflow-y-auto border-t border-line bg-ink py-1 font-mono text-xs"
        >
          {logs.length === 0 && <li className="px-3 py-1 font-sans text-muted">기록이 없습니다.</li>}
          {logs.map((log, i) => (
            <li key={i} className="flex gap-2 px-3 py-0.5">
              <time className="shrink-0 text-muted tabular-nums">
                {log.time === undefined ? "--:--:--" : clock.format(log.time)}
              </time>
              <span className={`shrink-0 ${LEVELS[log.level].color}`}>{LEVELS[log.level].text}</span>
              <span className="min-w-0 break-words whitespace-pre-wrap">
                {log.text}
                {log.source && <span className="block text-muted">{log.source}</span>}
              </span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
