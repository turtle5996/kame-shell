import { invoke } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useRef, useState, type ClipboardEvent, type DragEvent, type PointerEvent, type ReactNode } from "react";
import { LIVE_NAMES, type LiveBackend } from "../liveAudio";
import {
  OVERLAY_CMD_EVENT,
  OVERLAY_LEVELS_EVENT,
  OVERLAY_STATE_EVENT,
  OVERLAY_VISIBILITY_EVENT,
  inCircle,
  inPill,
  scaleFromDrag,
  shouldClickThrough,
  type OverlayAttachment,
  type OverlayCmd,
  type OverlayFraming,
  type OverlayLevels,
  type OverlayState,
  type ResizeCorner,
} from "../overlayProtocol";
import { MAX_OVERLAY_SCALE, MIN_OVERLAY_SCALE } from "../preferences";
import { MicIcon, MicOffIcon } from "./Icons";
import type { HitRef } from "./Live2DCanvas";
import { NoteBadge } from "./NoteBadge";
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
/** Over the character, which dragging and clicking are for. */
const NOTE_ON_PILL = "pointer-events-none absolute left-1/2 z-20 -translate-x-1/2 bg-ink/90 text-[10px] leading-4";
const MAX_TEXT_FILE_BYTES = 50 * 1024;
const BASE_SIZES = {
  pillBust: [148, 64] as const,
  expandedBust: [340, 280] as const,
  pillFull: [150, 236] as const,
  expandedFull: [380, 340] as const,
};

const isTextLikeFile = (file: File) =>
  file.type.startsWith("text/") ||
  ["application/json", "application/xml", "application/javascript", "application/typescript"].includes(file.type) ||
  /\.(txt|md|markdown|json|ya?ml|toml|xml|csv|tsv|log|ini|conf|env|rs|ts|tsx|js|jsx|mjs|cjs|py|go|java|kt|c|h|cc|cpp|hpp|cs|rb|php|sh|bash|zsh|ps1|sql|html?|css|scss|svg)$/i.test(file.name);

const readAsDataUrl = (file: File) =>
  new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result ?? ""));
    reader.onerror = () => reject(reader.error ?? new Error("read failed"));
    reader.readAsDataURL(file);
  });

async function toOverlayAttachment(file: File): Promise<OverlayAttachment> {
  if (file.type.startsWith("image/")) {
    const url = await readAsDataUrl(file);
    const comma = url.indexOf(",");
    const data = comma >= 0 ? url.slice(comma + 1) : url;
    return { name: file.name || "image.png", mimeType: file.type, data, size: file.size, kind: "image" };
  }
  if (isTextLikeFile(file)) {
    const raw = await file.text();
    const truncated = raw.length > MAX_TEXT_FILE_BYTES ? `${raw.slice(0, MAX_TEXT_FILE_BYTES)}\n…(잘림)` : raw;
    return { name: file.name, mimeType: file.type || "text/plain", data: truncated, size: file.size, kind: "text" };
  }
  return { name: file.name, mimeType: file.type || "application/octet-stream", data: "", size: file.size, kind: "binary" };
}

function ResizeGrip({
  corner = "bottom-right",
  scale,
  baseSize,
  onResize,
  onResizeEnd,
}: {
  corner?: ResizeCorner;
  scale: number;
  baseSize: readonly [number, number];
  onResize: (next: number) => void;
  onResizeEnd: (finalScale: number) => void;
}) {
  const drag = useRef<{ x: number; y: number; startScale: number; lastScale: number } | null>(null);
  useEffect(() => () => {
    delete document.body.dataset.resizing;
  }, []);
  const topLeft = corner === "top-left";
  return (
    <div
      role="presentation"
      title="드래그해서 크기 조절"
      data-grip
      onLostPointerCapture={() => delete document.body.dataset.resizing}
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        e.stopPropagation();
        e.currentTarget.setPointerCapture(e.pointerId);
        document.body.dataset.resizing = "";
        drag.current = { x: e.screenX, y: e.screenY, startScale: scale, lastScale: scale };
      }}
      onPointerMove={(e) => {
        const d = drag.current;
        if (!d) return;
        e.stopPropagation();
        const next = scaleFromDrag(
          corner,
          d.startScale,
          e.screenX - d.x,
          e.screenY - d.y,
          baseSize,
          MIN_OVERLAY_SCALE,
          MAX_OVERLAY_SCALE,
        );
        if (next !== d.lastScale) {
          d.lastScale = next;
          onResize(next);
        }
      }}
      onPointerUp={(e) => {
        const d = drag.current;
        if (!d) return;
        e.stopPropagation();
        drag.current = null;
        delete document.body.dataset.resizing;
        if (e.currentTarget.hasPointerCapture(e.pointerId)) {
          e.currentTarget.releasePointerCapture(e.pointerId);
        }
        onResizeEnd(d.lastScale);
      }}
      onPointerCancel={() => {
        const d = drag.current;
        drag.current = null;
        delete document.body.dataset.resizing;
        if (d) onResizeEnd(d.lastScale);
      }}
      className={`absolute z-20 grid size-5 cursor-nwse-resize p-1 text-white/0 transition-colors group-hover:text-white/45 hover:text-white/80 ${
        topLeft ? "top-0 left-0 place-items-start" : "right-0 bottom-0 place-items-end"
      }`}
    >
      <svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" aria-hidden>
        <path d={topLeft ? "M1 7L7 1M1 3.5L3.5 1" : "M9 3L3 9M9 6.5L6.5 9"} />
      </svg>
    </div>
  );
}

function ResizeGrips({
  scale,
  baseSize,
  onResize,
  onResizeEnd,
}: {
  scale: number;
  baseSize: readonly [number, number];
  onResize: (next: number) => void;
  onResizeEnd: (finalScale: number) => void;
}) {
  return (
    <>
      <ResizeGrip corner="top-left" scale={scale} baseSize={baseSize} onResize={onResize} onResizeEnd={onResizeEnd} />
      <ResizeGrip corner="bottom-right" scale={scale} baseSize={baseSize} onResize={onResize} onResizeEnd={onResizeEnd} />
    </>
  );
}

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

const SPEAKING_HOLD_MS = 380;

function moodOf(s: OverlayState, level: OverlayLevels, holdSpeaking = false): OrbMood {
  if (s.status === "error") return "error";
  if (s.status === "connecting") return "connecting";
  if (s.status !== "live") return "idle";
  if (level.ai > 0.03 || holdSpeaking) return "speaking";
  if (s.toolStatus) return "thinking";
  return "listening";
}

function useStableMood(state: OverlayState, levels: React.RefObject<OverlayLevels>): OrbMood {
  const [mood, setMood] = useState<OrbMood>(() => moodOf(state, levels.current));
  const lastSpokeAt = useRef(0);
  useEffect(() => {
    const update = () => {
      const now = Date.now();
      if (state.status === "live" && levels.current.ai > 0.03) lastSpokeAt.current = now;
      else if (state.status !== "live") lastSpokeAt.current = 0;
      const hold = lastSpokeAt.current > 0 && now - lastSpokeAt.current < SPEAKING_HOLD_MS;
      setMood(moodOf(state, levels.current, hold));
    };
    update();
    const id = setInterval(update, 80);
    return () => clearInterval(id);
  }, [state, levels]);
  return mood;
}

/** Tracks user-initiated window drags so the character reacts with a surprised face while moved. */
function useWindowDrag() {
  const [dragging, setDragging] = useState(false);
  const draggingRef = useRef(false);
  const timerRef = useRef<number | null>(null);

  const scheduleEnd = (ms: number) => {
    if (timerRef.current !== null) clearTimeout(timerRef.current);
    timerRef.current = window.setTimeout(() => {
      timerRef.current = null;
      draggingRef.current = false;
      setDragging(false);
    }, ms);
  };

  useEffect(() => {
    let alive = true;
    const unlisten = getCurrentWindow().onMoved(() => {
      if (!alive || !draggingRef.current || "resizing" in document.body.dataset) return;
      scheduleEnd(600);
    });
    return () => {
      alive = false;
      if (timerRef.current !== null) clearTimeout(timerRef.current);
      void unlisten.then((off) => off()).catch(() => {});
    };
  }, []);

  const beginDrag = () => {
    draggingRef.current = true;
    setDragging(true);
    scheduleEnd(900);
    void getCurrentWindow()
      .startDragging()
      .catch(() => {})
      .finally(() => {
        if (draggingRef.current) scheduleEnd(450);
      });
  };

  return { dragging, beginDrag };
}

/** While `on`, clicks beside the character, the resize grip and `data-interactive` go to the apps behind. */
function useClickThrough(on: boolean, hit: HitRef) {
  useEffect(() => {
    if (!on) return;
    let alive = true;
    let through = false;
    let timer = 0;
    const poll = async () => {
      try {
        const [x, y] = await invoke<[number, number]>("overlay_cursor");
        const grips = Array.from(document.querySelectorAll("[data-grip], [data-interactive]"), (el) => el.getBoundingClientRect());
        const next = shouldClickThrough(x, y, {
          resizing: "resizing" in document.body.dataset,
          grips,
          hit: hit.current,
        });
        if (alive && next !== through) {
          through = next;
          await invoke("overlay_click_through", { through });
        }
      } catch (err) {
        console.warn("[overlay] click-through:", err);
        if (alive && through) {
          through = false;
          run("overlay_click_through", { through: false });
        }
        return;
      }
      if (alive) timer = window.setTimeout(poll, 50);
    };
    void poll();
    return () => {
      alive = false;
      clearTimeout(timer);
      run("overlay_click_through", { through: false });
    };
  }, [on, hit]);
}

/** Shows that the microphone is muted during a call, and unmutes on click. */
function MutedBadge({ className = "" }: { className?: string }) {
  return (
    <button
      type="button"
      data-interactive
      aria-label="음소거 해제"
      title="마이크 음소거됨 (클릭하여 해제)"
      onPointerDown={(e) => e.stopPropagation()}
      onClick={() => send({ type: "toggle_mute" })}
      className={`pointer-events-auto z-20 grid size-6 shrink-0 place-items-center rounded-full border border-danger/50 bg-[#251b1a]/95 text-danger shadow-sm hover:border-danger/80 hover:bg-[#332322] ${className}`}
    >
      <MicOffIcon size={12} />
    </button>
  );
}

/** Shows that the AI sees the screen, and stops it. */
function SharingBadge({ className = "" }: { className?: string }) {
  return (
    <div
      data-interactive
      onPointerDown={(e) => e.stopPropagation()}
      className={`pointer-events-auto z-20 flex shrink-0 items-center gap-1 rounded-full bg-red-600 py-0.5 pr-0.5 pl-1.5 text-[10px] leading-4 whitespace-nowrap text-white ${className}`}
    >
      <span className="size-1.5 animate-pulse rounded-full bg-white" />
      화면 공유 중
      <button type="button" onClick={() => send({ type: "stop_screen_share" })} className="rounded-full bg-black/30 px-1.5 hover:bg-black/50">
        중지
      </button>
    </div>
  );
}

/** Places mute and screen-share badges side by side above the collapsed character. */
export function OverlayTopBadges({
  muted,
  screenSharing,
  className = "",
}: {
  muted: boolean;
  screenSharing: boolean;
  className?: string;
}) {
  if (!muted && !screenSharing) return null;
  return (
    <div data-top-badges className={`pointer-events-none z-30 flex items-center justify-center gap-1 ${className}`}>
      {muted && <MutedBadge />}
      {screenSharing && <SharingBadge />}
    </div>
  );
}

function Pill({
  state,
  levels,
  onExpand,
  onResize,
  onResizeEnd,
  framing,
  scale,
}: {
  state: OverlayState;
  levels: React.RefObject<OverlayLevels>;
  onExpand: () => void;
  onResize: (next: number) => void;
  onResizeEnd: (finalScale: number) => void;
  framing: OverlayFraming;
  scale: number;
}) {
  const down = useRef<{ x: number; y: number; dragged: boolean } | null>(null);
  const mood = useStableMood(state, levels);
  const { dragging, beginDrag } = useWindowDrag();
  const level = () => Math.max(levels.current.mic, levels.current.ai);
  const hit: HitRef = useRef(null);
  const pillRef = useRef<HTMLDivElement>(null);
  const orbRef = useRef<HTMLDivElement>(null);
  const showMuted = (state.status === "live" || state.status === "connecting") && state.muted;
  const isLive2dFull = framing === "full" && state.avatarKind === "live2d" && !!state.avatar;
  const onCharacter = (e: PointerEvent) => hit.current?.(e.clientX, e.clientY) ?? true;
  useEffect(() => {
    if (isLive2dFull) return;
    const transparentCard = (state.opacity ?? 0.9) < 0.05;
    const radiusRatio = state.avatar ? 1 : 0.94;
    hit.current = (x, y) => {
      if (transparentCard) {
        const rect = orbRef.current?.getBoundingClientRect();
        return rect ? inCircle(x, y, rect, 4, radiusRatio) : true;
      }
      const rect = pillRef.current?.getBoundingClientRect();
      return rect ? inPill(x, y, rect) : true;
    };
  }, [isLive2dFull, state.opacity, state.avatar]);
  useClickThrough(true, hit);

  const startWindowDrag = (e: PointerEvent) => {
    if (e.button !== 0 || e.target !== e.currentTarget) return;
    beginDrag();
  };
  const onCharDown = (e: PointerEvent) => {
    if (e.button !== 0) return;
    e.stopPropagation();
    // Beside the character, a press only moves the window.
    if (!onCharacter(e)) return beginDrag();
    down.current = { x: e.clientX, y: e.clientY, dragged: false };
  };
  const onCharMove = (e: PointerEvent<HTMLElement>) => {
    e.currentTarget.style.cursor = onCharacter(e) ? "pointer" : "default";
    const d = down.current;
    if (!d || d.dragged || e.buttons === 0) return;
    if (Math.hypot(e.clientX - d.x, e.clientY - d.y) > DRAG_PX) {
      d.dragged = true;
      beginDrag();
    }
  };
  const onCharUp = (e: PointerEvent) => {
    e.stopPropagation();
    const d = down.current;
    down.current = null;
    if (d && !d.dragged) onExpand();
  };

  if (isLive2dFull) {
    return (
      <div
        onPointerDown={startWindowDrag}
        style={cardStyle(state.opacity)}
        className="group relative flex h-full w-full flex-col items-center justify-center rounded-2xl text-text select-none"
      >
        <div
          role="button"
          tabIndex={0}
          aria-label="캐릭터 눌러서 미니 창 펼치기"
          onPointerDown={onCharDown}
          onPointerMove={onCharMove}
          onPointerUp={onCharUp}
          onKeyDown={(e) => (e.key === "Enter" || e.key === " ") && onExpand()}
          className="flex items-center justify-center"
        >
          <OrbCanvas
            hitRef={hit}
            mood={mood}
            level={level}
            size={Math.round(138 * scale)}
            height={Math.round(206 * scale)}
            framing="full"
            expression={state.expression}
            dragging={dragging}
            avatar={state.avatar}
            avatarKind={state.avatarKind}
            cubismCoreUrl={state.cubismCoreUrl}
          />
        </div>
        <OverlayTopBadges muted={showMuted} screenSharing={!!state.screenSharing} className="absolute top-1 left-1/2 -translate-x-1/2" />
        {state.noteRecording && <NoteBadge target={state.noteTarget} className={`${NOTE_ON_PILL} bottom-1`} />}
        <ResizeGrips scale={scale} baseSize={BASE_SIZES.pillFull} onResize={onResize} onResizeEnd={onResizeEnd} />
      </div>
    );
  }
  const av = Math.round(40 * scale);
  return (
    <div
      ref={pillRef}
      onPointerDown={startWindowDrag}
      style={cardStyle(state.opacity)}
      className="group relative flex h-full w-full items-center justify-center rounded-full border px-3 text-text select-none"
    >
      <div
        ref={orbRef}
        role="button"
        tabIndex={0}
        aria-label="캐릭터 눌러서 미니 창 펼치기"
        onPointerDown={onCharDown}
        onPointerMove={onCharMove}
        onPointerUp={onCharUp}
        onKeyDown={(e) => (e.key === "Enter" || e.key === " ") && onExpand()}
        className="relative cursor-pointer"
      >
        <OrbCanvas mood={mood} level={level} size={av} expression={state.expression} dragging={dragging} avatar={state.avatar} avatarKind={state.avatarKind} cubismCoreUrl={state.cubismCoreUrl} />
        <span className={`pointer-events-none absolute right-0 bottom-0 size-2 rounded-full ring-2 ring-[#090c0d] ${dotColor(state)}`} />
      </div>
      <OverlayTopBadges muted={showMuted} screenSharing={!!state.screenSharing} className="absolute top-0 left-1/2 -translate-x-1/2" />
      {state.noteRecording && <NoteBadge target={state.noteTarget} className={`${NOTE_ON_PILL} bottom-0`} />}
      <ResizeGrips scale={scale} baseSize={BASE_SIZES.pillBust} onResize={onResize} onResizeEnd={onResizeEnd} />
    </div>
  );
}

const ICON_BTN = "grid size-6 place-items-center rounded-md text-muted hover:bg-white/10 hover:text-text";

interface AttachedFile {
  id: number;
  file: File;
  preview?: string;
}

let nextAttachedId = 1;

function Expanded({
  state,
  levels,
  onCollapse,
  onResize,
  onResizeEnd,
  framing,
  scale,
}: {
  state: OverlayState;
  levels: React.RefObject<OverlayLevels>;
  onCollapse: () => void;
  onResize: (next: number) => void;
  onResizeEnd: (finalScale: number) => void;
  framing: OverlayFraming;
  scale: number;
}) {
  const hit: HitRef = useRef(null);
  const full = framing === "full" && state.avatarKind === "live2d" && !!state.avatar;
  const [text, setText] = useState("");
  const [hint, setHint] = useState("");
  const [files, setFiles] = useState<AttachedFile[]>([]);
  const [draggingFile, setDraggingFile] = useState(false);
  const dragDepth = useRef(0);
  const pressed = useRef<{ x: number; y: number } | null>(null);
  const mood = useStableMood(state, levels);
  const { dragging, beginDrag } = useWindowDrag();
  const active = state.status === "live" || state.status === "connecting";
  useEffect(() => {
    return () => {
      files.forEach((f) => f.preview && URL.revokeObjectURL(f.preview));
    };
  }, []);
  const level = () => Math.max(levels.current.mic, levels.current.ai);
  const backend = state.backend ?? state.defaultBackend;
  const backendName = backend && Object.hasOwn(LIVE_NAMES, backend) ? LIVE_NAMES[backend as LiveBackend] : "";
  const label =
    state.status === "error" ? "오류" : state.status === "connecting" ? "연결 중…" : state.status === "live" ? (mood === "speaking" ? "말하는 중" : "듣는 중") : "대기 중";

  const addFiles = (picked: Iterable<File>) => {
    const added = [...picked].map((file) => ({
      id: nextAttachedId++,
      file,
      preview: file.type.startsWith("image/") ? URL.createObjectURL(file) : undefined,
    }));
    if (added.length === 0) return;
    setFiles((prev) => [...prev, ...added]);
    setHint("");
  };

  const removeFile = (id: number) => {
    setFiles((prev) => {
      const target = prev.find((f) => f.id === id);
      if (target?.preview) URL.revokeObjectURL(target.preview);
      return prev.filter((f) => f.id !== id);
    });
  };

  const hasFiles = (e: DragEvent) => Array.from(e.dataTransfer.types).includes("Files");

  const onDragEnter = (e: DragEvent) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    dragDepth.current += 1;
    setDraggingFile(true);
  };
  const onDragOver = (e: DragEvent) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = "copy";
  };
  const onDragLeave = (e: DragEvent) => {
    if (!hasFiles(e)) return;
    dragDepth.current = Math.max(0, dragDepth.current - 1);
    if (dragDepth.current === 0) setDraggingFile(false);
  };
  const onDrop = (e: DragEvent) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    dragDepth.current = 0;
    setDraggingFile(false);
    addFiles(e.dataTransfer.files);
  };
  const onPaste = (e: ClipboardEvent) => {
    const { files: pasted, types } = e.clipboardData;
    const richText = types.includes("text/plain") && types.includes("text/html");
    if (pasted.length === 0 || richText) return;
    e.preventDefault();
    addFiles(pasted);
  };

  const submit = async () => {
    const t = text.trim();
    if (!t && files.length === 0) return;
    if (!active) return setHint("통화를 시작한 뒤 보낼 수 있어요.");
    let attachments: OverlayAttachment[] = [];
    if (files.length > 0) {
      try {
        attachments = await Promise.all(files.map((f) => toOverlayAttachment(f.file)));
      } catch {
        return setHint("첨부 파일을 읽지 못했어요.");
      }
    }
    send({ type: "send_text", text: t, attachments: attachments.length > 0 ? attachments : undefined });
    files.forEach((f) => f.preview && URL.revokeObjectURL(f.preview));
    setFiles([]);
    setText("");
    setHint("");
  };

  return (
    <div
      style={cardStyle(state.opacity)}
      onDragEnter={onDragEnter}
      onDragOver={onDragOver}
      onDragLeave={onDragLeave}
      onDrop={onDrop}
      className={`group relative flex h-full w-full flex-col rounded-2xl border text-text select-none ${draggingFile ? "ring-2 ring-shell" : ""}`}
    >
      {draggingFile && (
        <div className="pointer-events-none absolute inset-0 z-30 grid place-items-center rounded-2xl bg-shell/15 text-xs font-medium text-shell backdrop-blur-[1px]">
          여기에 놓아 첨부
        </div>
      )}

      <div
        data-tauri-drag-region
        onPointerDown={(e) => {
          if (e.button === 0 && !(e.target instanceof HTMLElement && e.target.closest("button"))) {
            beginDrag();
          }
        }}
        className="flex items-center gap-1.5 px-3 pt-2 pb-1"
      >
        <span className={`pointer-events-none size-2 rounded-full ${dotColor(state)}`} />
        <span data-tauri-drag-region className="min-w-0 flex-1 truncate text-xs text-muted">
          {state.activeNodeName || "KAME"}
          {backendName && <span className="ml-1.5 rounded bg-white/10 px-1.5 py-px text-[10px]">{backendName}</span>}
        </span>
        <div className="flex items-center gap-0.5 opacity-0 transition-opacity group-hover:opacity-100 focus-within:opacity-100">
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
      </div>

      {((active && state.muted) || state.screenSharing || state.noteRecording) && (
        <div data-top-badges className="mx-3 flex flex-wrap items-center gap-1.5">
          {active && state.muted && <MutedBadge />}
          {state.screenSharing && <SharingBadge />}
          {state.noteRecording && <NoteBadge target={state.noteTarget} className="text-[10px] leading-4" />}
        </div>
      )}

      <div className="flex min-h-0 flex-1 items-center gap-3 px-3">
        <div
          role="button"
          tabIndex={0}
          aria-label="캐릭터 눌러서 미니 창 접기"
          onKeyDown={(e) => (e.key === "Enter" || e.key === " ") && onCollapse()}
          onPointerDown={(e) => (pressed.current = { x: e.clientX, y: e.clientY })}
          onPointerMove={(e) => (e.currentTarget.style.cursor = (hit.current?.(e.clientX, e.clientY) ?? true) ? "pointer" : "default")}
          onClick={(e) => {
            const p = pressed.current;
            pressed.current = null;
            // No press here means the click began on the pill that just expanded.
            if (!p || Math.hypot(e.clientX - p.x, e.clientY - p.y) > DRAG_PX) return;
            if (!(hit.current?.(e.clientX, e.clientY) ?? true)) return;
            onCollapse();
          }}
          className="shrink-0"
        >
          <OrbCanvas
            hitRef={hit}
            mood={mood}
            level={level}
            size={full ? Math.round(136 * scale) : Math.round(72 * scale)}
            height={full ? Math.round(210 * scale) : undefined}
            framing={full ? "full" : "bust"}
            expression={state.expression}
            dragging={dragging}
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
        {files.length > 0 && (
          <div className="mb-1.5 flex flex-wrap gap-1">
            {files.map((f) => (
              <span
                key={f.id}
                className="inline-flex max-w-full items-center gap-1 rounded-md border border-line bg-ink/80 px-1.5 py-0.5 text-[10px] text-text"
              >
                {f.preview && <img src={f.preview} alt="" className="size-4 rounded-sm object-cover" />}
                <span className="max-w-[120px] truncate">{f.file.name}</span>
                <button
                  type="button"
                  aria-label="첨부 제거"
                  onClick={() => removeFile(f.id)}
                  className="text-muted hover:text-text"
                >
                  ×
                </button>
              </span>
            ))}
          </div>
        )}
        <input
          value={text}
          onChange={(e) => setText(e.target.value)}
          onPaste={onPaste}
          onKeyDown={(e) => e.key === "Enter" && !e.nativeEvent.isComposing && void submit()}
          placeholder="AI에게 글로 보내기… (파일 드래그 첨부)"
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
          {state.muted ? <MicOffIcon size={14} /> : <MicIcon size={14} />}
        </button>
      </div>

      <ResizeGrips
        scale={scale}
        baseSize={full ? BASE_SIZES.expandedFull : BASE_SIZES.expandedBust}
        onResize={onResize}
        onResizeEnd={onResizeEnd}
      />
    </div>
  );
}

export function OverlayApp() {
  const { state, levels } = useOverlayState();
  const [visible, setVisible] = useState(false);
  const [expanded, setExpanded] = useState(false);
  const [dragScale, setDragScale] = useState<number | null>(null);
  const scale = dragScale ?? state.scale ?? 1.2;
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
  const onResizeEnd = (finalScale: number) => {
    setDragScale(null);
    send({ type: "set_scale", scale: finalScale });
  };
  if (!visible) return null;
  return expanded ? (
    <Expanded
      state={state}
      levels={levels}
      framing={framing}
      scale={scale}
      onCollapse={() => setExpanded(false)}
      onResize={setDragScale}
      onResizeEnd={onResizeEnd}
    />
  ) : (
    <Pill
      state={state}
      levels={levels}
      framing={framing}
      scale={scale}
      onExpand={() => setExpanded(true)}
      onResize={setDragScale}
      onResizeEnd={onResizeEnd}
    />
  );
}
