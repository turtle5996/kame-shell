import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef, useState } from "react";
import type { ComputerPointer, ComputerStatus, DirectCuNotch } from "../types";
import type { PointerShape } from "../preferences";

type Payload = ComputerPointer & { shape: PointerShape };

const MOVE_MS = 380;
const BUBBLE_MS = 1800;
const GREEN = "#3fb950";

const CSS = `
@keyframes kame-ripple { from { transform: translate(-50%, -50%) scale(0.2); opacity: 0.9; } to { transform: translate(-50%, -50%) scale(1); opacity: 0; } }
@keyframes kame-press { 0%, 100% { transform: scale(1); } 40% { transform: scale(0.8); } }
@keyframes kame-glow { 0%, 100% { box-shadow: 0 0 8px 2px rgba(63,185,80,0.5); } 50% { box-shadow: 0 0 20px 6px rgba(63,185,80,0.85); } }
`;

/** The cursor's drawing; its hot spot is the origin. */
function Shape({ shape }: { shape: PointerShape }) {
  if (shape === "dot") {
    return <circle cx="0" cy="0" r="9" fill="#ff5a36" stroke="#fff" strokeWidth="2.5" />;
  }
  if (shape === "clover") {
    return (
      <g fill={GREEN} stroke="#1d6b2c" strokeWidth="1.2" strokeLinejoin="round">
        {[0, 90, 180, 270].map((deg) => (
          <path key={deg} transform={`rotate(${deg})`} d="M0 -1.5 C-9 -6 -9 -17 0 -17 C9 -17 9 -6 0 -1.5Z" />
        ))}
        <path d="M0 1 Q3 10 8 15" fill="none" strokeWidth="2.4" strokeLinecap="round" />
      </g>
    );
  }
  return <path d="M0 0 L0 17 L4.4 13 L7.2 19.5 L10 18.3 L7.2 11.9 L13 11.9 Z" fill="#fff" stroke="#111" strokeWidth="1.5" strokeLinejoin="round" />;
}

/** The pill at the top that says what a computer task is doing and how to stop it. */
function StatusPill({ status, notch }: { status: ComputerStatus | null; notch: DirectCuNotch | null }) {
  const focus = notch?.focus && <span className="shrink-0 rounded-full bg-violet-400/20 px-2 py-0.5 text-[11px] text-violet-200">집중</span>;
  if (!status) {
    if (!notch) return null;
    const dot = { idle: "bg-emerald-400", listen: "animate-pulse bg-sky-300", busy: "animate-pulse bg-amber-300", done: "bg-emerald-300", error: "bg-red-400" };
    return (
      <div className="absolute top-10 left-1/2 flex max-w-[68vw] -translate-x-1/2 items-center gap-2 rounded-full bg-black/95 px-4 py-2 text-xs font-medium whitespace-nowrap text-white shadow-xl ring-1 ring-white/10">
        <span className={`size-2 shrink-0 rounded-full ${dot[notch.tone]}`} />
        {focus}<span className="truncate">{notch.label}</span>
      </div>
    );
  }
  const confirming = status.state === "confirming";
  const aborted = status.state === "aborted";
  return (
    <div
      className={`absolute top-10 left-1/2 flex max-w-[80vw] -translate-x-1/2 items-center gap-2 px-4 py-2 text-sm font-medium text-white shadow-lg ${
        confirming ? "w-max rounded-2xl" : "rounded-full whitespace-nowrap"
      } ${
        aborted ? "bg-red-600/85" : confirming ? "border-2 border-amber-400 bg-amber-950/90" : "bg-black/95 ring-1 ring-white/10"
      }`}
    >
      {aborted ? (
        <span>작업 중단됨</span>
      ) : (
        <>
          <span className={`size-2 shrink-0 animate-pulse rounded-full ${confirming ? "bg-amber-400" : "bg-green-400"}`} />
          {focus}
          <span className={confirming ? "min-w-0 break-words whitespace-pre-wrap" : "truncate"}>{confirming ? "승인 필요 · " + status.confirm_prompt : status.status_text || "실행 중…"}</span>
          <span className="shrink-0 text-xs text-white/65">
            {confirming ? '음성으로 "진행해" / "취소" · Esc×2 중단' : "Esc×2 중단"}
          </span>
        </>
      )}
    </div>
  );
}

/** The reticle around what is about to be clicked. */
function Highlight({ x, y, label }: { x: number; y: number; label: string | null }) {
  return (
    <div className="absolute top-0 left-0" style={{ transform: `translate(${x}px, ${y}px)` }}>
      <span
        className="absolute -top-6 -left-6 size-12 rounded-full border-2"
        style={{ borderColor: GREEN, animation: "kame-glow 1.2s ease-in-out infinite" }}
      />
      {label && (
        <span
          className="absolute -top-12 -translate-x-1/2 rounded-full bg-black/80 px-2 py-0.5 text-xs font-medium whitespace-nowrap text-white"
          style={{ left: 0 }}
        >
          {label}
        </span>
      )}
    </div>
  );
}

/** Transparent, click-through full-screen window with the AI's virtual cursor. */
export function PointerApp() {
  const [pos, setPos] = useState<{ x: number; y: number } | null>(null);
  const [animate, setAnimate] = useState(false);
  const [shape, setShape] = useState<PointerShape>("arrow");
  const [ripples, setRipples] = useState<number[]>([]);
  const [bubble, setBubble] = useState<{ id: number; text: string; keys: boolean } | null>(null);
  const [notch, setNotch] = useState<DirectCuNotch | null>(null);
  const [status, setStatus] = useState<ComputerStatus | null>(null);
  const last = useRef<{ x: number; y: number } | null>(null);
  const counter = useRef(0);

  useEffect(() => {
    const show = (p: Payload) => {
      setShape(p.shape);
      const target =
        p.x !== null && p.y !== null
          ? { x: p.x, y: p.y }
          : (last.current ?? { x: window.innerWidth / 2, y: window.innerHeight / 2 });
      // The first move of a session starts where it ends, instead of sweeping in from a corner.
      setAnimate(last.current !== null);
      last.current = target;
      setPos(target);
      const id = ++counter.current;
      if (p.action === "click" || p.action === "double_click" || p.action === "right_click") {
        setRipples((r) => [...r, id]);
        window.setTimeout(() => setRipples((r) => r.filter((n) => n !== id)), 700);
      } else if (p.text_preview) {
        setBubble({ id, text: p.text_preview, keys: p.action === "hotkey" });
        window.setTimeout(() => setBubble((b) => (b?.id === id ? null : b)), BUBBLE_MS);
      }
    };
    const off = listen<Payload>("kame://pointer", (e) => show(e.payload));
    // The window was made for an action that came before this page was listening.
    invoke<Payload | null>("pointer_take").then((p) => p && show(p), (e) => console.error("pointer_take failed", e));
    return () => void off.then((f) => f());
  }, []);

  useEffect(() => {
    const show = (s: ComputerStatus) => setStatus(s.state === "idle" ? null : s);
    const off = listen<ComputerStatus>("kame://pointer-status", (e) => show(e.payload));
    invoke<ComputerStatus | null>("pointer_status_take").then(
      (s) => s && show(s),
      (e) => console.error("pointer_status_take failed", e),
    );
    return () => void off.then((f) => f());
  }, []);

  useEffect(() => {
    let updated = false;
    const off = listen<DirectCuNotch | null>("kame://pointer-notch", ({ payload }) => {
      updated = true;
      setNotch(payload);
    });
    void off.then(() => invoke<DirectCuNotch | null>("pointer_notch_current"))
      .then((value) => { if (!updated) setNotch(value); });
    return () => void off.then((f) => f());
  }, []);

  useEffect(() => {
    if (!pos) return;
    const timer = window.setTimeout(() => setPos(null), 3000);
    return () => clearTimeout(timer);
  }, [pos]);

  useEffect(() => {
    if (status?.state !== "aborted") return;
    const timer = window.setTimeout(() => setStatus(null), 1500);
    return () => clearTimeout(timer);
  }, [status]);

  if (!pos && !status && !notch) return null;
  const busy = status?.state === "running" || status?.state === "confirming";
  const flip = pos !== null && pos.x > window.innerWidth - 260;
  const pressing = ripples.length > 0;
  return (
    <div className="pointer-events-none fixed inset-0 overflow-hidden select-none">
      <style>{CSS}</style>
      <StatusPill status={status} notch={notch} />
      {busy && status.highlight_x !== null && status.highlight_y !== null && (
        <Highlight x={status.highlight_x} y={status.highlight_y} label={status.highlight_label} />
      )}
      {pos && (
        <div
          className="absolute top-0 left-0"
          style={{
            transform: `translate(${pos.x}px, ${pos.y}px)`,
            transition: animate ? `transform ${MOVE_MS}ms cubic-bezier(0.22, 1, 0.36, 1)` : "none",
          }}
        >
          {ripples.map((id) => (
            <span
              key={id}
              className="absolute top-0 left-0 size-14 rounded-full border-2"
              style={{ borderColor: shape === "clover" ? GREEN : "#ff5a36", background: "rgba(255,255,255,0.18)", animation: "kame-ripple 600ms ease-out forwards" }}
            />
          ))}
          <svg
            width="40"
            height="40"
            viewBox="-20 -20 40 40"
            className="absolute overflow-visible drop-shadow-[0_2px_3px_rgba(0,0,0,0.45)]"
            style={{ left: -20, top: -20, animation: pressing ? "kame-press 250ms ease-out" : undefined }}
            key={pressing ? "press" : "idle"}
          >
            <Shape shape={shape} />
          </svg>
          {bubble && (
            <div
              key={bubble.id}
              className="absolute top-6 flex max-w-60 items-center gap-1 rounded-lg bg-black/80 px-2.5 py-1.5 text-sm font-medium whitespace-nowrap text-white shadow-lg"
              style={flip ? { right: 14 } : { left: 14 }}
            >
              {bubble.keys ? (
                bubble.text.split("+").map((k, i) => (
                  <kbd key={i} className="rounded border border-white/40 bg-white/15 px-1.5 font-mono text-xs leading-5">
                    {k}
                  </kbd>
                ))
              ) : (
                <span className="truncate">{bubble.text}</span>
              )}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
