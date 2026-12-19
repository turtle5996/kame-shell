import { useEffect, useRef, useState, type ReactNode } from "react";
import { DESKTOP, MOBILE, toUrl } from "../browserPage";
import type { BrowserLog } from "../types";
import { usePageFrames, type Browser } from "../useBrowser";
import { PageView } from "./PageView";

const TOOL =
  "shrink-0 rounded-md px-2 py-1 text-muted hover:bg-raised hover:text-text disabled:opacity-40 disabled:hover:bg-transparent disabled:hover:text-muted";

/** The AI's Chromium, live: what it shows, and the user's clicks and keys for it. */
export function BrowserPanel({ browser, visible }: { browser: Browser; visible: boolean }) {
  const { state, busy, streaming } = browser;
  const [draft, setDraft] = useState<string | null>(null);
  const [invalid, setInvalid] = useState(false);
  const frame = usePageFrames(browser, visible);
  const picture = streaming ? frame : browser.shot;

  // The AI may have opened its page in another size than chosen here.
  const mobile = state.active && !busy ? (state.mobile ?? browser.mobile) : browser.mobile;
  const url = state.url;

  // Without frames from the server, a new page or a new error is worth a new picture.
  // Compared by value, because taking a picture may itself be announced as an update.
  const { capture } = browser;
  const seen = JSON.stringify([state.active, state.url, state.title, state.error_count, state.loading]);
  useEffect(() => {
    if (streaming || busy || !visible || !state.active) return;
    // Pages announce several changes while loading.
    const timer = window.setTimeout(() => void capture(), 400);
    return () => clearTimeout(timer);
    // Not on `busy`: a request ends with a picture of its own.
  }, [seen, visible, streaming, state.active, capture]);

  const reset = () => {
    setDraft(null);
    setInvalid(false);
  };
  const submit = () => {
    const next = toUrl(draft ?? url);
    setInvalid(!next);
    if (!next) return;
    setDraft(null);
    void browser.open(next);
  };
  const changeViewport = (next: boolean) => {
    if (next === mobile) return;
    browser.setMobile(next);
    // Reopened in that size, so the page is laid out for it.
    if (state.active) void browser.open(state.url, next);
  };

  return (
    <section className="flex min-h-0 flex-1 flex-col" aria-label="AI 브라우저">
      <form
        className="flex flex-wrap items-center gap-x-2 gap-y-1 border-b border-line p-2"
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
            reset();
          }}
          aria-label="주소"
          aria-invalid={invalid}
          placeholder="localhost:5173"
          spellCheck={false}
          autoCapitalize="off"
          autoComplete="off"
          className={`min-w-48 flex-1 rounded-md border bg-ink px-2 py-1 font-mono text-xs ${
            invalid ? "border-danger" : "border-line"
          }`}
        />
        <div className="flex items-center gap-1">
          <button type="submit" className={TOOL} disabled={busy}>
            이동
          </button>
          <button
            type="button"
            className={TOOL}
            disabled={!url || busy}
            onClick={() => {
              reset();
              void browser.open(url);
            }}
          >
            새로고침
          </button>
          <Toggle
            label="화면 크기"
            disabled={busy}
            value={mobile ? "mobile" : "desktop"}
            options={[
              ["desktop", "데스크톱", `${DESKTOP.width}px`],
              ["mobile", `모바일 (${MOBILE.width}px)`, "휴대폰 너비로 표시"],
            ]}
            onChange={(next) => changeViewport(next === "mobile")}
          />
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
      </form>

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

      {picture && state.active ? (
        <PageView browser={browser} picture={picture} />
      ) : (
        <Empty>
          {busy
            ? "AI 브라우저에서 여는 중…"
            : state.active
              ? "AI 브라우저 화면을 기다리는 중…"
              : "주소를 입력하면 AI의 Chromium으로 열어 여기에 실시간으로 표시합니다."}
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

const LEVELS: Record<BrowserLog["level"], { text: string; color: string }> = {
  error: { text: "오류", color: "text-danger" },
  warning: { text: "경고", color: "text-amber-300" },
  info: { text: "로그", color: "text-muted" },
};
const clock = new Intl.DateTimeFormat("ko", { timeStyle: "medium", hour12: false });

/** Console of the AI's Chromium. */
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
