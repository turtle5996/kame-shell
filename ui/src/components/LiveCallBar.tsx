import { useEffect, useRef, useState } from "react";
import { LIVE_NAMES } from "../liveAudio";
import type { LiveVoice } from "../useLiveVoice";
import { MicIcon, MicOffIcon, PhoneIcon } from "./Icons";
import { CallLines } from "./LiveCallHistory";

/** How far each bar follows the level: the middle ones move the most. */
const BARS = [0.45, 0.75, 1, 0.75, 0.45];
const REST = 0.16;

/** White for the user, green for the AI. */
function Meter({ levels }: { levels: LiveVoice["levels"] }) {
  const root = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const bars = [...root.current!.children] as HTMLElement[];
    let shown = 0;
    let frame = requestAnimationFrame(function draw(time) {
      const { mic, ai } = levels();
      const level = Math.max(mic, ai);
      // Up at once, down slowly, as a level meter does.
      shown = level > shown ? level : shown + (level - shown) * 0.12;
      root.current!.dataset.speaker = ai > 0.03 ? "ai" : "user";
      bars.forEach((bar, i) => {
        const sway = 0.8 + 0.2 * Math.sin(time / 90 + i * 1.7);
        bar.style.transform = `scaleY(${REST + (1 - REST) * shown * BARS[i]! * sway})`;
      });
      frame = requestAnimationFrame(draw);
    });
    return () => cancelAnimationFrame(frame);
  }, [levels]);
  return (
    <div ref={root} aria-hidden className="group flex h-6 shrink-0 items-center gap-[3px]">
      {BARS.map((_, i) => (
        <span
          key={i}
          style={{ transform: `scaleY(${REST})` }}
          className="h-full w-[3px] rounded-full bg-text/80 transition-colors duration-200 group-data-[speaker=ai]:bg-shell"
        />
      ))}
    </div>
  );
}

/** Floats above everything, the settings too, for as long as a live call goes on. */
export function LiveCallBar({ live }: { live: LiveVoice }) {
  const { status, backend, muted, transcript, log, toolStatus, error } = live;
  const [showLog, setShowLog] = useState(false);
  const logEnd = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (showLog) logEnd.current?.scrollIntoView({ block: "end" });
  }, [showLog, log]);
  if (status === "idle") return null;
  const failed = status === "error";
  const MuteIcon = muted ? MicOffIcon : MicIcon;
  return (
    <section
      aria-label="라이브 통화"
      className="live-bar absolute top-3 left-1/2 z-30 flex w-max max-w-[min(680px,calc(100%-32px))] -translate-x-1/2 items-center gap-3 rounded-2xl border border-line bg-panel/95 py-2 pr-2 pl-4 text-xs shadow-[0_12px_40px_rgb(0_0_0/0.55)]"
    >
      {!failed && <Meter levels={live.levels} />}
      {backend && (
        <span className="shrink-0 rounded-full border border-shell/40 px-2 py-0.5 text-[11px] text-shell">
          {LIVE_NAMES[backend]}
        </span>
      )}
      {failed ? (
        <p role="alert" className="selectable min-w-0 break-words text-danger">
          {error}
        </p>
      ) : (
        <div className="min-w-32 flex-1">
          {error && (
            <p role="alert" className="selectable break-words text-danger">
              {error}
            </p>
          )}
          {transcript.length === 0 ? (
            <p role="status" className="text-muted">
              {status === "connecting" ? "연결 중…" : muted ? "음소거됨" : "말씀하세요"}
            </p>
          ) : (
            transcript.map(({ role, text }, i) => (
              <p key={i} className={`flex gap-1.5 ${role === "user" ? "text-muted" : "text-text"}`}>
                <span className="shrink-0">{role === "user" ? "나" : "AI"}</span>
                {/* Cut off at its start, as the newest words are at the end. */}
                <span dir="rtl" className="min-w-0 truncate">
                  <bdi dir="ltr">{text}</bdi>
                </span>
              </p>
            ))
          )}
        </div>
      )}
      {toolStatus && (
        <span
          role="status"
          title={toolStatus}
          className="max-w-52 shrink-0 truncate rounded-full bg-shell/15 px-2.5 py-0.5 text-shell"
        >
          {toolStatus}
        </span>
      )}
      <div className="flex shrink-0 items-center gap-1.5">
        <button
          type="button"
          aria-expanded={showLog}
          title="이번 통화의 전체 대화와 도구 실행"
          onClick={() => setShowLog(!showLog)}
          className={`h-8 rounded-full border px-2.5 ${showLog ? "border-shell/50 text-shell" : "border-line hover:bg-line"}`}
        >
          내역
        </button>
        {failed ? (
          <>
            {backend && (
              <button
                type="button"
                onClick={() => live.start(backend)}
                className="rounded-full border border-line px-3 py-1 hover:bg-line"
              >
                다시 걸기
              </button>
            )}
            <button type="button" onClick={live.stop} className="rounded-full px-3 py-1 text-muted hover:bg-raised hover:text-text">
              닫기
            </button>
          </>
        ) : (
          <>
            <button
              type="button"
              aria-label="음소거"
              aria-pressed={muted}
              title={muted ? "음소거 해제" : "음소거"}
              onClick={live.toggleMute}
              className={`grid size-8 place-items-center rounded-full border ${
                muted ? "border-danger/50 bg-danger/10 text-danger" : "border-line hover:bg-line"
              }`}
            >
              <MuteIcon />
            </button>
            <button
              type="button"
              onClick={live.stop}
              className="flex h-8 items-center gap-1.5 rounded-full bg-red-600 px-3 font-semibold text-white hover:bg-red-500"
            >
              <PhoneIcon size={14} className="rotate-[135deg]" />
              통화 종료
            </button>
          </>
        )}
      </div>
      {showLog && (
        <div className="selectable absolute top-full right-0 left-0 mt-2 max-h-80 min-w-80 overflow-y-auto rounded-2xl border border-line bg-panel/95 p-3 shadow-[0_12px_40px_rgb(0_0_0/0.55)]">
          <CallLines lines={log} />
          <div ref={logEnd} />
        </div>
      )}
    </section>
  );
}
