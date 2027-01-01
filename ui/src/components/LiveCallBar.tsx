import { invoke, isTauri } from "@tauri-apps/api/core";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { LIVE_NAMES } from "../liveAudio";
import { formatShortcut } from "../overlayProtocol";
import { MAX_AUDIO_GAIN, setPreferences, usePreferences } from "../preferences";
import type { LiveVoice } from "../useLiveVoice";
import { MicIcon, MicOffIcon, PhoneIcon } from "./Icons";
import { NoteBadge } from "./NoteBadge";
import { UnreadFiles } from "./UnreadFiles";
import { LiveMusicControls } from "./LiveMusicControls";
import { CallLines } from "./LiveCallHistory";

/** How far each bar follows the level: the middle ones move the most. */
const BARS = [0.45, 0.75, 1, 0.75, 0.45];
const REST = 0.16;
const MARGIN = 8;
const POS_KEY = "kame.liveBarPos";
const PIN_KEY = "kame.liveBarPinned";
const DRAG_PX = 4;

function loadPinned(): boolean {
  try {
    const raw = localStorage.getItem(PIN_KEY);
    if (raw === "0") return false;
    if (raw === "1") return true;
  } catch {
    // ignore storage errors
  }
  return true;
}

function savePinned(pinned: boolean) {
  try {
    localStorage.setItem(PIN_KEY, pinned ? "1" : "0");
  } catch {
    // ignore storage errors
  }
}

interface BarPos {
  x: number;
  y: number;
}

function loadPos(): BarPos | null {
  try {
    const raw = localStorage.getItem(POS_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw);
    if (typeof parsed?.x === "number" && typeof parsed?.y === "number") {
      return { x: parsed.x, y: parsed.y };
    }
  } catch {
    // ignore storage errors
  }
  return null;
}

function savePos(pos: BarPos | null) {
  try {
    if (pos) localStorage.setItem(POS_KEY, JSON.stringify(pos));
    else localStorage.removeItem(POS_KEY);
  } catch {
    // ignore storage errors
  }
}

function clampPos(pos: BarPos, el: HTMLElement | null): BarPos {
  const w = el?.offsetWidth ?? 0;
  const h = el?.offsetHeight ?? 0;
  const maxX = Math.max(MARGIN, window.innerWidth - w - MARGIN);
  const maxY = Math.max(MARGIN, window.innerHeight - h - MARGIN);
  return {
    x: Math.min(Math.max(MARGIN, pos.x), maxX),
    y: Math.min(Math.max(MARGIN, pos.y), maxY),
  };
}

function GripIcon() {
  return (
    <svg width="10" height="14" viewBox="0 0 10 14" fill="currentColor" aria-hidden className="shrink-0">
      <circle cx="2.5" cy="2.5" r="1.2" />
      <circle cx="7.5" cy="2.5" r="1.2" />
      <circle cx="2.5" cy="7" r="1.2" />
      <circle cx="7.5" cy="7" r="1.2" />
      <circle cx="2.5" cy="11.5" r="1.2" />
      <circle cx="7.5" cy="11.5" r="1.2" />
    </svg>
  );
}

function CollapseIcon() {
  return (
    <svg
      width="14"
      height="14"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
      className="shrink-0"
    >
      <path d="M5 12h14" />
    </svg>
  );
}

function ExpandIcon() {
  return (
    <svg
      width="14"
      height="14"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
      className="shrink-0"
    >
      <path d="M15 3h6v6M9 21H3v-6M21 3l-7 7M3 21l7-7" />
    </svg>
  );
}

function OverlayIcon() {
  return (
    <svg
      width="14"
      height="14"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
      className="shrink-0"
    >
      <rect x="3" y="4" width="18" height="14" rx="2" />
      <rect x="11" y="10" width="8" height="6" rx="1" fill="currentColor" fillOpacity="0.25" />
    </svg>
  );
}

function PinIcon() {
  return (
    <svg
      width="13"
      height="13"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
      className="shrink-0"
    >
      <path d="M12 17v5" />
      <path d="M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z" />
    </svg>
  );
}

function MoveIcon() {
  return (
    <svg
      width="13"
      height="13"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
      className="shrink-0"
    >
      <path d="m5 9-3 3 3 3" />
      <path d="m9 5 3-3 3 3" />
      <path d="m15 19-3 3-3-3" />
      <path d="m19 9 3 3-3 3" />
      <path d="M2 12h20" />
      <path d="M12 2v20" />
    </svg>
  );
}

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

function VolumeIcon({ muted }: { muted?: boolean }) {
  return (
    <svg
      width="14"
      height="14"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
      className="shrink-0"
    >
      <path d="M11 5 6 9H2v6h4l5 4V5Z" />
      {muted ? (
        <path d="m22 9-6 6M16 9l6 6" />
      ) : (
        <>
          <path d="M15.54 8.46a5 5 0 0 1 0 7.07" />
          <path d="M19.07 4.93a10 10 0 0 1 0 14.14" />
        </>
      )}
    </svg>
  );
}

/** Floats above everything, the settings too, for as long as a live call goes on. */
export function LiveCallBar({ live, onOpenFiles }: { live: LiveVoice; onOpenFiles?: () => void }) {
  const { status, reconnecting, backend, muted, transcript, log, toolStatus, error, noteRecording, noteTarget } = live;
  const { micVolume, liveVoiceVolume, liveMusicVolume, liveMusicDucking, micShortcut, liveCallShortcutEnabled, liveCallShortcut } = usePreferences();
  const voicePercent = Math.round(liveVoiceVolume * 100);
  const [showLog, setShowLog] = useState(false);
  const [showVolume, setShowVolume] = useState(false);
  const [selectedPlaylist, setSelectedPlaylist] = useState("");
  const [collapsed, setCollapsed] = useState(false);
  const [pos, setPos] = useState<BarPos | null>(() => loadPos());
  const [pinned, setPinned] = useState<boolean>(() => loadPinned());
  const [dragging, setDragging] = useState(false);
  const barRef = useRef<HTMLElement>(null);
  const volumeRef = useRef<HTMLDivElement>(null);
  const dragRef = useRef<{ pointerId: number; offsetX: number; offsetY: number; startX: number; startY: number; moved: boolean } | null>(null);
  const logEnd = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (showLog && !collapsed) logEnd.current?.scrollIntoView({ block: "end" });
  }, [showLog, collapsed, log]);

  useEffect(() => {
    if (status === "idle") {
      setCollapsed(false);
      setSelectedPlaylist("");
      setShowLog(false);
      setShowVolume(false);
    }
  }, [status]);

  const reclamp = useCallback(() => {
    setPos((prev) => {
      if (!prev || !barRef.current) return prev;
      const next = clampPos(prev, barRef.current);
      if (next.x === prev.x && next.y === prev.y) return prev;
      savePos(next);
      return next;
    });
  }, []);

  useLayoutEffect(() => {
    if (status !== "idle") reclamp();
  }, [status, collapsed, pinned, transcript.length, toolStatus, error, noteRecording, live.unreadFiles, reclamp]);

  useEffect(() => {
    window.addEventListener("resize", reclamp);
    return () => window.removeEventListener("resize", reclamp);
  }, [reclamp]);

  useEffect(() => {
    if (status === "idle" || typeof ResizeObserver === "undefined") return;
    const el = barRef.current;
    if (!el) return;
    const observer = new ResizeObserver(() => reclamp());
    observer.observe(el);
    return () => observer.disconnect();
  }, [status, collapsed, reclamp]);

  useLayoutEffect(() => {
    const bar = barRef.current;
    const popover = volumeRef.current;
    if (!bar || !popover) return;
    const place = () => {
      const rect = bar.getBoundingClientRect();
      const above = rect.top;
      const below = window.innerHeight - rect.bottom;
      popover.style.bottom = above >= below ? "calc(100% + 8px)" : "";
      popover.style.top = above >= below ? "" : "calc(100% + 8px)";
      popover.style.maxHeight = `${Math.max(0, Math.max(above, below) - 2 * MARGIN)}px`;
      popover.style.right = `${Math.min(0, rect.right - popover.offsetWidth - MARGIN)}px`;
    };
    place();
    window.addEventListener("resize", place);
    const observer = typeof ResizeObserver !== "undefined" ? new ResizeObserver(place) : null;
    observer?.observe(bar);
    return () => {
      window.removeEventListener("resize", place);
      observer?.disconnect();
    };
  }, [showVolume, status, collapsed, pos]);

  const onPointerDown = (e: React.PointerEvent<HTMLElement>) => {
    if (pinned || e.button !== 0) return;
    const target = e.target as HTMLElement;
    if (target.closest("button, a, input, select, textarea, .selectable")) return;
    const el = barRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    dragRef.current = {
      pointerId: e.pointerId,
      offsetX: e.clientX - rect.left,
      offsetY: e.clientY - rect.top,
      startX: e.clientX,
      startY: e.clientY,
      moved: false,
    };
    e.currentTarget.setPointerCapture(e.pointerId);
  };

  const onPointerMove = (e: React.PointerEvent<HTMLElement>) => {
    const drag = dragRef.current;
    if (!drag || drag.pointerId !== e.pointerId) return;
    if (!drag.moved) {
      if (Math.hypot(e.clientX - drag.startX, e.clientY - drag.startY) <= DRAG_PX) return;
      drag.moved = true;
      setDragging(true);
    }
    const next = clampPos(
      { x: e.clientX - drag.offsetX, y: e.clientY - drag.offsetY },
      barRef.current,
    );
    setPos(next);
  };

  const endDrag = (e: React.PointerEvent<HTMLElement>) => {
    const drag = dragRef.current;
    if (!drag || drag.pointerId !== e.pointerId) return;
    dragRef.current = null;
    if (!drag.moved) return;
    setDragging(false);
    const next = clampPos(
      { x: e.clientX - drag.offsetX, y: e.clientY - drag.offsetY },
      barRef.current,
    );
    setPos(next);
    savePos(next);
  };

  const resetPos = () => {
    setPos(null);
    savePos(null);
  };

  const changePinned = (next: boolean) => {
    setPinned(next);
    savePinned(next);
    if (next) setDragging(false);
  };

  if (status === "idle") return null;
  const failed = status === "error";
  const endShortcut = !failed && liveCallShortcutEnabled ? ` (${formatShortcut(liveCallShortcut)})` : "";
  const MuteIcon = muted ? MicOffIcon : MicIcon;

  const positionStyle = pos
    ? { left: `${pos.x}px`, top: `${pos.y}px` }
    : undefined;
  const positionClass = pos
    ? ""
    : "right-4 bottom-4";

  if (collapsed) {
    return (
      <section
        ref={barRef}
        aria-label="라이브 통화"
        style={positionStyle}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={endDrag}
        onPointerCancel={endDrag}
        className={`live-bar fixed ${positionClass} z-30 flex max-w-[calc(100%-32px)] flex-wrap items-center gap-2 rounded-[20px] border border-line bg-panel/95 py-1.5 pr-1.5 pl-2.5 text-xs shadow-[0_12px_40px_rgb(0_0_0/0.55)] select-none ${
          pinned ? "" : dragging ? "cursor-grabbing" : "cursor-grab"
        }`}
      >
        {!pinned && (
          <span
            title="드래그하여 이동 · 더블클릭 시 우측 하단"
            onDoubleClick={resetPos}
            className="text-muted/70 hover:text-text"
          >
            <GripIcon />
          </span>
        )}
        {failed ? (
          <span className="size-2 shrink-0 rounded-full bg-danger" aria-hidden />
        ) : (
          <Meter levels={live.levels} />
        )}
        {backend && (
          <span className="shrink-0 text-[11px] font-medium text-shell">
            {LIVE_NAMES[backend]}
          </span>
        )}
        {noteRecording && <NoteBadge target={noteTarget} className="text-[11px]" />}
        {!failed && (
          <button
            type="button"
            aria-label="음소거"
            aria-pressed={muted}
            title={`${muted ? "음소거 해제" : "음소거"} (${formatShortcut(micShortcut)})`}
            onClick={live.toggleMute}
            className={`grid size-7 place-items-center rounded-full border ${
              muted ? "border-danger/50 bg-danger/10 text-danger" : "border-line hover:bg-line"
            }`}
          >
            <MuteIcon size={14} />
          </button>
        )}
        <button
          type="button"
          aria-label="라이브 통화 펼치기"
          title="펼치기"
          onClick={() => setCollapsed(false)}
          className="grid size-7 place-items-center rounded-full border border-line hover:bg-line"
        >
          <ExpandIcon />
        </button>
        <button
          type="button"
          aria-label={failed ? "닫기" : "통화 종료"}
          title={failed ? "닫기" : `통화 종료${endShortcut}`}
          onClick={live.stop}
          className="grid size-7 place-items-center rounded-full bg-red-600 text-white hover:bg-red-500"
        >
          <PhoneIcon size={13} className="rotate-[135deg]" />
        </button>
      </section>
    );
  }

  return (
    <section
      ref={barRef}
      aria-label="라이브 통화"
      style={positionStyle}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={endDrag}
      onPointerCancel={endDrag}
      className={`live-bar fixed ${positionClass} z-30 flex w-fit max-w-[min(780px,calc(100%-32px))] flex-col gap-1.5 rounded-2xl border border-line bg-panel/95 p-2 text-xs shadow-[0_12px_40px_rgb(0_0_0/0.55)] select-none ${
        pinned ? "" : dragging ? "cursor-grabbing" : "cursor-grab"
      }`}
    >
      <div
        data-live-bar-controls
        className="flex min-w-0 flex-wrap items-center justify-between gap-x-2.5 gap-y-1.5"
      >
        <div className="flex min-w-0 items-center gap-2">
          {!pinned && (
            <span
              title="드래그하여 이동 · 더블클릭 시 우측 하단"
              onDoubleClick={resetPos}
              className="flex h-6 shrink-0 items-center px-0.5 text-muted/70 hover:text-text"
            >
              <GripIcon />
            </span>
          )}
          {failed ? (
            <span className="size-2 shrink-0 rounded-full bg-danger" aria-hidden />
          ) : (
            <Meter levels={live.levels} />
          )}
          {backend && (
            <span className="shrink-0 rounded-full border border-shell/40 px-2 py-0.5 text-[11px] whitespace-nowrap text-shell">
              {LIVE_NAMES[backend]}
            </span>
          )}
        </div>
        <div className="ml-auto flex min-w-0 max-w-full flex-wrap items-center justify-end gap-1.5">
          {!failed && (
            <button
              type="button"
              aria-label="볼륨 조절"
              aria-expanded={showVolume}
              title="마이크 · AI 음성 볼륨"
              onClick={() => {
                setShowLog(false);
                setShowVolume((v) => !v);
              }}
              className={`grid size-8 shrink-0 place-items-center rounded-full border ${
                showVolume ? "border-shell/50 text-shell" : "border-line hover:bg-line"
              }`}
            >
              <VolumeIcon muted={voicePercent === 0} />
            </button>
          )}
          <button
            type="button"
            aria-expanded={showLog}
            title="이번 통화의 전체 대화와 도구 실행"
            onClick={() => {
              setShowVolume(false);
              setShowLog(!showLog);
            }}
            className={`h-8 shrink-0 rounded-full border px-2.5 whitespace-nowrap ${showLog ? "border-shell/50 text-shell" : "border-line hover:bg-line"}`}
          >
            내역
          </button>
          {onOpenFiles && (
            <button
              type="button"
              title="라이브 보관함: 음성 메모와 파일"
              onClick={onOpenFiles}
              className="flex h-8 shrink-0 items-center gap-1.5 rounded-full border border-line px-2.5 whitespace-nowrap hover:bg-line"
            >
              보관함
              <UnreadFiles count={live.unreadFiles} />
            </button>
          )}
          {failed ? (
            <div className="flex shrink-0 items-center gap-1.5">
              {backend && (
                <button
                  type="button"
                  onClick={() => live.start(backend)}
                  className="h-8 rounded-full border border-line px-3 whitespace-nowrap hover:bg-line"
                >
                  다시 걸기
                </button>
              )}
              <button
                type="button"
                onClick={live.stop}
                className="h-8 rounded-full px-3 whitespace-nowrap text-muted hover:bg-raised hover:text-text"
              >
                닫기
              </button>
            </div>
          ) : (
            <div className="flex shrink-0 items-center gap-1.5">
              <button
                type="button"
                aria-label="음소거"
                aria-pressed={muted}
                title={`${muted ? "음소거 해제" : "음소거"} (${formatShortcut(micShortcut)})`}
                onClick={live.toggleMute}
                className={`grid size-8 shrink-0 place-items-center rounded-full border ${
                  muted ? "border-danger/50 bg-danger/10 text-danger" : "border-line hover:bg-line"
                }`}
              >
                <MuteIcon />
              </button>
              <button
                type="button"
                title={`통화 종료${endShortcut}`}
                onClick={live.stop}
                className="flex h-8 shrink-0 items-center gap-1.5 rounded-full bg-red-600 px-3 font-semibold whitespace-nowrap text-white hover:bg-red-500"
              >
                <PhoneIcon size={14} className="rotate-[135deg]" />
                통화 종료
              </button>
            </div>
          )}
          <div className="flex shrink-0 items-center gap-1.5">
            {isTauri() && (
              <button
                type="button"
                aria-label="화면 위로 띄우기"
                title="화면 위로 띄우기"
                onClick={() => void invoke("overlay_toggle").catch(() => {})}
                className="grid size-8 shrink-0 place-items-center rounded-full border border-line text-muted hover:bg-line hover:text-text"
              >
                <OverlayIcon />
              </button>
            )}
            <div
              role="group"
              aria-label="위치 모드"
              className="flex shrink-0 items-center rounded-full border border-line p-0.5"
            >
              <button
                type="button"
                aria-label="위치 고정"
                aria-pressed={pinned}
                title="위치 고정 (더블클릭 시 우측 하단)"
                onClick={() => changePinned(true)}
                onDoubleClick={resetPos}
                className={`grid size-7 place-items-center rounded-full ${
                  pinned ? "bg-shell/20 text-shell" : "text-muted hover:bg-line hover:text-text"
                }`}
              >
                <PinIcon />
              </button>
              <button
                type="button"
                aria-label="자유 이동"
                aria-pressed={!pinned}
                title="자유 이동 (드래그하여 이동)"
                onClick={() => changePinned(false)}
                className={`grid size-7 place-items-center rounded-full ${
                  !pinned ? "bg-shell/20 text-shell" : "text-muted hover:bg-line hover:text-text"
                }`}
              >
                <MoveIcon />
              </button>
            </div>
            <button
              type="button"
              aria-label="라이브 통화 접기"
              title="접기"
              onClick={() => {
                setShowLog(false);
                setShowVolume(false);
                setCollapsed(true);
              }}
              className="grid size-8 shrink-0 place-items-center rounded-full border border-line text-muted hover:bg-line hover:text-text"
            >
              <CollapseIcon />
            </button>
          </div>
        </div>
      </div>
      <div
        data-live-bar-status
        className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 border-t border-line/60 px-0.5 pt-1.5"
      >
        {failed ? (
          <p role="alert" className="selectable min-w-0 flex-1 cursor-text break-words text-danger">
            {error}
          </p>
        ) : (
          <div className="min-w-[min(160px,100%)] flex-1 overflow-hidden">
            {error && (
              <p role="alert" className="selectable cursor-text break-words text-danger">
                {error}
              </p>
            )}
            {transcript.length === 0 || reconnecting ? (
              <p role="status" className="truncate text-muted">
                {status === "connecting" ? (reconnecting ? "재연결 중…" : "연결 중…") : muted ? "음소거됨" : "말씀하세요"}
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
        {(noteRecording || toolStatus) && (
          <div className="flex max-w-full flex-wrap items-center gap-1.5">
            {noteRecording && <NoteBadge target={noteTarget} className="text-[11px]" />}
            {toolStatus && (
              <span
                role="status"
                title={toolStatus}
                className="max-w-[min(14rem,100%)] truncate rounded-full bg-shell/15 px-2.5 py-0.5 text-shell"
              >
                {toolStatus}
              </span>
            )}
          </div>
        )}
      </div>
      {showVolume && !failed && (
        <div
          ref={volumeRef}
          className="selectable absolute flex w-80 max-w-[calc(100vw-32px)] cursor-default flex-col gap-2.5 overflow-y-auto overscroll-contain rounded-2xl border border-line bg-panel/95 p-3 shadow-[0_12px_40px_rgb(0_0_0/0.55)]"
        >
          {([
            ["마이크", "마이크 볼륨", "micVolume", micVolume, MAX_AUDIO_GAIN],
            ["AI 음성", "실시간 음성 볼륨", "liveVoiceVolume", liveVoiceVolume, MAX_AUDIO_GAIN],
            ["음악", "음악 볼륨", "liveMusicVolume", liveMusicVolume, 1],
          ] as const).map(([label, aria, key, volume, max]) => {
            const percent = Math.round(volume * 100);
            return (
              <label key={key} className="flex items-center gap-2.5">
                <span className="w-12 shrink-0 text-[11px] text-muted">{label}</span>
                <input
                  type="range"
                  aria-label={aria}
                  aria-valuetext={`${percent}%`}
                  min={0}
                  max={max * 100}
                  step={key === "liveMusicVolume" ? 1 : 5}
                  value={percent}
                  onChange={(e) => setPreferences({ [key]: e.target.valueAsNumber / 100 })}
                  className="min-w-0 flex-1 cursor-pointer accent-shell"
                />
                <span className="w-10 shrink-0 text-right text-[11px] text-muted tabular-nums">{percent}%</span>
              </label>
            );
          })}
          <div role="group" aria-label="덕킹 모드" className="flex items-center gap-2.5">
            <span className="w-12 shrink-0 text-[11px] text-muted">덕킹 모드</span>
            <div className="flex flex-1 rounded-lg bg-ink p-0.5">
              {([["smart", "스마트"], ["ai_only", "AI만"], ["off", "끄기"]] as const).map(([mode, label]) => (
                <button key={mode} type="button" aria-pressed={liveMusicDucking === mode}
                  onClick={() => setPreferences({ liveMusicDucking: mode })}
                  className="flex-1 rounded-md py-1 text-muted hover:text-text aria-pressed:bg-shell/15 aria-pressed:text-shell">
                  {label}
                </button>
              ))}
            </div>
          </div>
          <LiveMusicControls
            key={live.musicServer?.url}
            live={live}
            selected={selectedPlaylist}
            setSelected={setSelectedPlaylist}
          />
        </div>
      )}
      {showLog && (
        <div
          className={`selectable absolute right-0 left-0 max-h-80 min-w-[min(320px,100%)] cursor-text overflow-y-auto rounded-2xl border border-line bg-panel/95 p-3 shadow-[0_12px_40px_rgb(0_0_0/0.55)] ${
            pos === null || pos.y > window.innerHeight * 0.55 ? "bottom-full mb-2" : "top-full mt-2"
          }`}
        >
          <CallLines lines={log} />
          <div ref={logEnd} />
        </div>
      )}
    </section>
  );
}
