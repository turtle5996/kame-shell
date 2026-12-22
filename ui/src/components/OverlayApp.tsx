import { invoke } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useRef, useState, type PointerEvent, type ReactNode } from "react";
import { LIVE_NAMES, type LiveBackend } from "../liveAudio";
import {
  OVERLAY_CMD_EVENT,
  OVERLAY_LEVELS_EVENT,
  OVERLAY_STATE_EVENT,
  OVERLAY_VISIBILITY_EVENT,
  type OverlayCmd,
  type OverlayFraming,
  type OverlayLevels,
  type OverlayState,
} from "../overlayProtocol";
import { OrbCanvas, type OrbMood } from "./OrbCanvas";

const EMPTY: OverlayState = {
  status: "idle",
  muted: false,
  backend: null,
  transcript: [],
  toolStatus: "",
  error: "",
  activeNodeName: "",
  avatar: "",
  opacity: 0.9,
  scale: 1.2,
  framing: "full",
  defaultBackend: null,
};
const DRAG_PX = 4;

const cardStyle = (opacity: number | undefined) => {
  const a = typeof opacity === "number" && Number.isFinite(opacity) ? Math.min(1, Math.max(0, opacity)) : 0.9;
  return {
    backgroundColor: `rgba(9, 12, 13, ${a})`,
    borderColor: a < 0.05 ? "transparent" : `rgba(255, 255, 255, ${0.12 * a})`,
  };
};

const send = (cmd: OverlayCmd) => void emit(OVERLAY_CMD_EVENT, cmd);
const run = (command: string, args?: Record<string, unknown>) => void invoke(command, args).catch(() => {});

function Svg({ children, size = 14 }: { children: ReactNode; size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
      {children}
    </svg>
  );
}
const MicOff = () => (
  <Svg size={12}>
    <path d="M12 3a3 3 0 0 0-3 3v5a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3zM5 11a7 7 0 0 0 14 0M12 18v3" />
    <path d="M3 3l18 18" />
  </Svg>
);
const Mic = () => (
  <Svg>
    <path d="M12 3a3 3 0 0 0-3 3v5a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3zM5 11a7 7 0 0 0 14 0M12 18v3" />
  </Svg>
);

const dotColor = (s: OverlayState) =>
  s.status === "live" ? "bg-emerald-400" : s.status === "connecting" ? "bg-amber-400" : s.status === "error" ? "bg-danger" : "bg-muted";

function useOverlayState() {
  const [state, setState] = useState<OverlayState>(EMPTY);
  const levels = useRef<OverlayLevels>({ mic: 0, ai: 0 });
  useEffect(() => {
    const offs: Promise<() => void>[] = [
      listen<OverlayState>(OVERLAY_STATE_EVENT, (e) => setState(e.payload)),
      listen<OverlayLevels>(OVERLAY_LEVELS_EVENT, (e) => {
        levels.current = e.payload;
      }),
    ];
    send({ type: "request_state" });
    return () => offs.forEach((p) => void p.then((off) => off()));
  }, []);
  return { state, levels };
}

function moodOf(s: OverlayState, level: OverlayLevels): OrbMood {
  if (s.status === "error") return "error";
  if (s.status === "connecting") return "connecting";
  if (s.status !== "live") return "idle";
  if (level.ai > 0.03) return "speaking";
  if (s.toolStatus) return "thinking";
  return "listening";
}

function Pill({ state, levels, onExpand, framing, scale }: { state: OverlayState; levels: React.RefObject<OverlayLevels>; onExpand: () => void; framing: OverlayFraming; scale: number }) {
  const down = useRef<{ x: number; y: number; dragged: boolean } | null>(null);
  const [mood, setMood] = useState<OrbMood>("idle");
  useEffect(() => {
    const id = setInterval(() => setMood(moodOf(state, levels.current)), 150);
    setMood(moodOf(state, levels.current));
    return () => clearInterval(id);
  }, [state, levels]);
  const level = () => Math.max(levels.current.mic, levels.current.ai);

  const onDown = (e: PointerEvent) => {
    if (e.button !== 0) return;
    down.current = { x: e.clientX, y: e.clientY, dragged: false };
  };
  const onMove = (e: PointerEvent) => {
    const d = down.current;
    if (!d || d.dragged || e.buttons === 0) return;
    if (Math.hypot(e.clientX - d.x, e.clientY - d.y) > DRAG_PX) {
      d.dragged = true;
      void getCurrentWindow().startDragging().catch(() => {});
    }
  };
  const onUp = () => {
    const d = down.current;
    down.current = null;
    if (d && !d.dragged) onExpand();
  };
  const hide = (
    <button
      type="button"
      title="숨기기"
      aria-label="숨기기"
      onPointerDown={(e) => e.stopPropagation()}
      onPointerUp={(e) => e.stopPropagation()}
      onKeyDown={(e) => e.stopPropagation()}
      onClick={(e) => {
        e.stopPropagation();
        run("overlay_hide");
      }}
      className="grid size-5 shrink-0 place-items-center rounded-full text-muted hover:bg-white/15 hover:text-text"
    >
      <Svg size={11}><path d="M6 6l12 12M18 6L6 18" /></Svg>
    </button>
  );
  if (framing === "full" && state.avatarKind === "live2d" && state.avatar) {
    return (
      <div
        role="button"
        tabIndex={0}
        aria-label="미니 창 펼치기"
        onPointerDown={onDown}
        onPointerMove={onMove}
        onPointerUp={onUp}
        onKeyDown={(e) => (e.key === "Enter" || e.key === " ") && onExpand()}
        style={cardStyle(state.opacity)}
        className="relative flex h-full w-full cursor-pointer flex-col items-center rounded-2xl text-text select-none"
      >
        <div className="absolute top-1 right-1 z-10 flex items-center gap-0.5 text-muted">
          {state.muted && state.status !== "idle" && (
            <span title="음소거" className="grid size-5 place-items-center rounded-full bg-danger/15 text-danger">
              <MicOff />
            </span>
          )}
          {hide}
        </div>
        <div className="pointer-events-none absolute top-1.5 left-2 z-10 flex items-center gap-1 text-muted">
          <span className={`size-2 rounded-full ${dotColor(state)}`} />
          <Svg size={12}><path d="M6 15l6-6 6 6" /></Svg>
        </div>
        <div className="pointer-events-none flex min-h-0 flex-1 items-center justify-center pt-5 pb-1">
          <OrbCanvas
            mood={mood}
            level={level}
            size={Math.round(138 * scale)}
            height={Math.round(206 * scale)}
            framing="full"
            expression={state.expression}
            avatar={state.avatar}
            avatarKind={state.avatarKind}
            cubismCoreUrl={state.cubismCoreUrl}
          />
        </div>
      </div>
    );
  }
  const av = Math.round(40 * scale);
  return (
    <div
      role="button"
      tabIndex={0}
      aria-label="미니 창 펼치기"
      onPointerDown={onDown}
      onPointerMove={onMove}
      onPointerUp={onUp}
      onKeyDown={(e) => (e.key === "Enter" || e.key === " ") && onExpand()}
      style={cardStyle(state.opacity)}
      className="flex h-full w-full cursor-pointer items-center gap-2 rounded-full border px-3 text-text select-none"
    >
      <div className="relative">
        <OrbCanvas mood={mood} level={level} size={av} expression={state.expression} avatar={state.avatar} avatarKind={state.avatarKind} cubismCoreUrl={state.cubismCoreUrl} />
        <span className={`absolute right-0 bottom-0 size-2 rounded-full ring-2 ring-[#090c0d] ${dotColor(state)}`} />
      </div>
      <div className="flex min-w-0 flex-1 items-center justify-end gap-1 text-muted">
        {state.muted && state.status !== "idle" && (
          <span title="음소거" className="grid size-5 place-items-center rounded-full bg-danger/15 text-danger">
            <MicOff />
          </span>
        )}
        <Svg size={13}>
          <path d="M6 15l6-6 6 6" />
        </Svg>
        {hide}
      </div>
    </div>
  );
}

const ICON_BTN = "grid size-6 place-items-center rounded-md text-muted hover:bg-white/10 hover:text-text";

function Expanded({ state, levels, onCollapse, framing, scale }: { state: OverlayState; levels: React.RefObject<OverlayLevels>; onCollapse: () => void; framing: OverlayFraming; scale: number }) {
  const [reaction, setReaction] = useState(0);
  const full = framing === "full" && state.avatarKind === "live2d" && !!state.avatar;
  const [text, setText] = useState("");
  const [hint, setHint] = useState("");
  const [mood, setMood] = useState<OrbMood>("idle");
  const active = state.status === "live" || state.status === "connecting";
  useEffect(() => {
    const id = setInterval(() => setMood(moodOf(state, levels.current)), 150);
    setMood(moodOf(state, levels.current));
    return () => clearInterval(id);
  }, [state, levels]);
  const level = () => Math.max(levels.current.mic, levels.current.ai);
  const backend = state.backend ?? state.defaultBackend;
  const backendName = backend && Object.hasOwn(LIVE_NAMES, backend) ? LIVE_NAMES[backend as LiveBackend] : "";
  const label =
    state.status === "error" ? "오류" : state.status === "connecting" ? "연결 중…" : state.status === "live" ? (mood === "speaking" ? "말하는 중" : "듣는 중") : "대기 중";

  const submit = () => {
    const t = text.trim();
    if (!t) return;
    if (!active) return setHint("통화를 시작한 뒤 보낼 수 있어요.");
    send({ type: "send_text", text: t });
    setText("");
    setHint("");
  };

  return (
    <div
      style={cardStyle(state.opacity)}
      className="flex h-full w-full flex-col rounded-2xl border text-text select-none"
    >
      <div
        data-tauri-drag-region
        onPointerDown={(e) => {
          if (e.button === 0 && e.target === e.currentTarget) void getCurrentWindow().startDragging().catch(() => {});
        }}
        className="flex items-center gap-1.5 px-3 pt-2 pb-1"
      >
        <span className={`pointer-events-none size-2 rounded-full ${dotColor(state)}`} />
        <span data-tauri-drag-region className="min-w-0 flex-1 truncate text-xs text-muted">
          {state.activeNodeName || "KAME"}
          {backendName && <span className="ml-1.5 rounded bg-white/10 px-1.5 py-px text-[10px]">{backendName}</span>}
        </span>
        <button type="button" title="접기" aria-label="접기" className={ICON_BTN} onClick={onCollapse}>
          <Svg><path d="M5 12h14" /></Svg>
        </button>
        <button type="button" title="메인 창 열기" aria-label="메인 창 열기" className={ICON_BTN} onClick={() => run("overlay_show_main")}>
          <Svg><path d="M15 3h6v6M10 14L21 3M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6" /></Svg>
        </button>
        <button type="button" title="숨기기" aria-label="숨기기" className={ICON_BTN} onClick={() => run("overlay_hide")}>
          <Svg><path d="M6 6l12 12M18 6L6 18" /></Svg>
        </button>
      </div>

      <div className="flex min-h-0 flex-1 items-center gap-3 px-3">
        <div role="button" tabIndex={-1} title="눌러서 반응 보기" onClick={() => setReaction((n) => n + 1)} className="shrink-0 cursor-pointer">
          <OrbCanvas
            mood={mood}
            level={level}
            size={full ? Math.round(136 * scale) : Math.round(72 * scale)}
            height={full ? Math.round(210 * scale) : undefined}
            framing={full ? "full" : "bust"}
            expression={state.expression}
            reactionTick={reaction}
            avatar={state.avatar}
            avatarKind={state.avatarKind}
            cubismCoreUrl={state.cubismCoreUrl}
          />
        </div>
        <div className="min-w-0 flex-1 text-xs">
          <div className="font-medium">{label}</div>
          {state.toolStatus && <div className="truncate text-shell">{state.toolStatus}</div>}
          {state.error ? (
            <div className="line-clamp-2 text-danger">{state.error}</div>
          ) : (
            state.transcript.slice(-2).map((l, i) => (
              <div key={i} className={`line-clamp-2 ${l.role === "user" ? "text-muted" : "text-text"}`}>
                {l.text}
              </div>
            ))
          )}
        </div>
      </div>

      <div className="px-3 pb-1">
        <input
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && !e.nativeEvent.isComposing && submit()}
          placeholder="AI에게 글로 보내기…"
          className="w-full rounded-lg border border-line bg-ink/60 px-2.5 py-1.5 text-xs outline-none focus:border-shell"
        />
        <div className="h-4 pt-0.5 text-[10px] text-muted">{hint}</div>
      </div>

      <div className="flex items-center gap-2 px-3 pb-3">
        <button
          type="button"
          onClick={() => send({ type: active ? "stop" : "start" })}
          className={`h-8 flex-1 rounded-full text-xs font-semibold text-white ${active ? "bg-red-600 hover:bg-red-500" : "bg-shell-deep hover:brightness-110"}`}
        >
          {active ? "통화 종료" : "통화 시작"}
        </button>
        <button
          type="button"
          disabled={!active}
          aria-pressed={state.muted}
          title={state.muted ? "음소거 해제" : "음소거"}
          onClick={() => send({ type: "toggle_mute" })}
          className={`grid size-8 place-items-center rounded-full border disabled:opacity-40 ${state.muted ? "border-danger/50 bg-danger/10 text-danger" : "border-line hover:bg-white/10"}`}
        >
          {state.muted ? <MicOff /> : <Mic />}
        </button>
      </div>
    </div>
  );
}

export function OverlayApp() {
  const { state, levels } = useOverlayState();
  const [visible, setVisible] = useState(false);
  const [expanded, setExpanded] = useState(false);
  const scale = state.scale ?? 1.2;
  const framing: OverlayFraming = state.framing ?? "full";
  useEffect(() => {
    const off = listen<{ visible: boolean }>(OVERLAY_VISIBILITY_EVENT, (e) => {
      setVisible(e.payload.visible);
    });
    invoke<boolean>("overlay_is_visible").then(setVisible).catch(() => {});
    return () => void off.then((fn) => fn());
  }, []);
  useEffect(() => {
    run("overlay_set_layout", { expanded, scale, framing });
  }, [expanded, scale, framing]);
  if (!visible) return null;
  return expanded ? (
    <Expanded state={state} levels={levels} framing={framing} scale={scale} onCollapse={() => setExpanded(false)} />
  ) : (
    <Pill state={state} levels={levels} framing={framing} scale={scale} onExpand={() => setExpanded(true)} />
  );
}
