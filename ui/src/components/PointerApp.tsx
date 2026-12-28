import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef, useState } from "react";
import type { ComputerPointer } from "../types";
import type { PointerShape } from "../preferences";

type Payload = ComputerPointer & { shape: PointerShape };

const MOVE_MS = 380;
const BUBBLE_MS = 1800;
const GREEN = "#3fb950";

const CSS = `
@keyframes kame-ripple { from { transform: translate(-50%, -50%) scale(0.2); opacity: 0.9; } to { transform: translate(-50%, -50%) scale(1); opacity: 0; } }
@keyframes kame-press { 0%, 100% { transform: scale(1); } 40% { transform: scale(0.8); } }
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

/** Transparent, click-through full-screen window with the AI's virtual cursor. */
export function PointerApp() {
  const [pos, setPos] = useState<{ x: number; y: number } | null>(null);
  const [animate, setAnimate] = useState(false);
  const [shape, setShape] = useState<PointerShape>("arrow");
  const [ripples, setRipples] = useState<number[]>([]);
  const [bubble, setBubble] = useState<{ id: number; text: string; keys: boolean } | null>(null);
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
      if (p.action === "click") {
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

  if (!pos) return null;
  const flip = pos.x > window.innerWidth - 260;
  const pressing = ripples.length > 0;
  return (
    <div className="pointer-events-none fixed inset-0 overflow-hidden select-none">
      <style>{CSS}</style>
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
    </div>
  );
}
