import { lazy, Suspense, useEffect, useRef, useState } from "react";
import type { AvatarKind, OverlayFraming } from "../overlayProtocol";
import { useMotion } from "../preferences";
import type { HitRef } from "./Live2DCanvas";

export type OrbMood = "idle" | "connecting" | "listening" | "speaking" | "thinking" | "error";

interface Props {
  mood: OrbMood;
  /** Loudness from 0 to 1; read at every frame, so it can change without rendering. */
  level?: number | (() => number);
  size: number;
  /** Height when taller than wide (full-body framing). */
  height?: number;
  framing?: OverlayFraming;
  /** Increment to trigger a reaction of the Live2D character. */
  reactionTick?: number;
  /** Expression requested by the live call AI. */
  expression?: { name: string; seq: number } | null;
  /** True while the user is dragging the overlay window. */
  dragging?: boolean;
  /** URL of an image or a Live2D .model3.json; the particle orb when empty. */
  avatar?: string;
  avatarKind?: AvatarKind;
  cubismCoreUrl?: string;
  /** Set for a full-body Live2D character, to tell it from the empty space around. */
  hitRef?: HitRef;
}

const Live2DCanvas = lazy(() => import("./Live2DCanvas"));

const TAU = Math.PI * 2;
const MOTES = 70;

const SPIN: Record<OrbMood, number> = { idle: 0.25, connecting: 1.2, listening: 0.5, speaking: 0.9, thinking: 1.8, error: 0.1 };
const HUE: Record<OrbMood, [number, number, number]> = {
  idle: [90, 170, 255],
  connecting: [120, 190, 255],
  listening: [80, 200, 255],
  speaking: [150, 230, 255],
  thinking: [130, 160, 255],
  error: [248, 113, 113],
};

interface Mote {
  a: number;
  r: number;
  z: number;
  speed: number;
  size: number;
  tone: number;
}

const makeMotes = (): Mote[] =>
  Array.from({ length: MOTES }, () => ({
    a: Math.random() * TAU,
    r: 0.25 + Math.sqrt(Math.random()) * 0.65,
    z: Math.random() * 2 - 1,
    speed: 0.5 + Math.random(),
    size: 0.6 + Math.random() * 1.2,
    tone: Math.random(),
  }));

/** A small swirl of blue motes, or a character inside a glowing ring. */
export function OrbCanvas({ mood, level = 0, size, height, framing = "bust", reactionTick, expression, dragging = false, avatar = "", avatarKind, cubismCoreUrl, hitRef }: Props) {
  const [live2dFailed, setLive2dFailed] = useState(false);
  useEffect(() => setLive2dFailed(false), [avatar, avatarKind, cubismCoreUrl]);
  const useLive2d = !!avatar && avatarKind === "live2d" && !live2dFailed;
  const useImage = !!avatar && avatarKind !== "live2d";
  const canvas = useRef<HTMLCanvasElement>(null);
  const ring = useRef<HTMLDivElement>(null);
  const moving = useMotion();
  const live = useRef({ mood, level });
  live.current = { mood, level };

  useEffect(() => {
    const el = canvas.current;
    const ringEl = ring.current;
    const ctx = el?.getContext("2d");
    const motes = makeMotes();
    let shown = 0;
    let t0 = performance.now();
    let spin = 0;
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    if (el) {
      el.width = Math.round(size * dpr);
      el.height = Math.round(size * dpr);
    }

    const draw = (now: number) => {
      const dt = Math.min(0.05, (now - t0) / 1000);
      t0 = now;
      const { mood: m, level: lv } = live.current;
      const raw = typeof lv === "function" ? lv() : lv;
      const target = m === "speaking" || m === "listening" ? Math.max(0, Math.min(1, raw)) : m === "thinking" ? 0.25 : 0;
      shown = target > shown ? target : shown + (target - shown) * 0.12;
      spin += dt * SPIN[m] * (moving ? 1 : 0);
      const [cr, cg, cb] = HUE[m];
      const pulse = moving ? 0.5 + 0.5 * Math.sin(now / (m === "connecting" ? 260 : 900)) : 0.5;

      if (ringEl) {
        const s = 1 + shown * 0.08 + pulse * 0.015;
        ringEl.style.transform = `scale(${s})`;
        ringEl.style.boxShadow = `0 0 ${6 + shown * 14}px ${1 + shown * 3}px rgba(${cr},${cg},${cb},${0.35 + shown * 0.4})`;
      }
      if (!ctx || !el) return;
      const c = (size * dpr) / 2;
      const R = c * 0.82;
      ctx.clearRect(0, 0, el.width, el.height);
      // Soft glow
      const glowR = R * (0.95 + shown * 0.25 + pulse * 0.05);
      const g = ctx.createRadialGradient(c, c, 0, c, c, glowR);
      g.addColorStop(0, `rgba(${cr},${cg},${cb},${0.35 + shown * 0.3})`);
      g.addColorStop(0.55, `rgba(${cr},${cg},${cb},0.12)`);
      g.addColorStop(1, `rgba(${cr},${cg},${cb},0)`);
      ctx.fillStyle = g;
      ctx.beginPath();
      ctx.arc(c, c, glowR, 0, TAU);
      ctx.fill();
      // Ripple
      if (m !== "idle" || moving) {
        const k = moving ? (now / 1800) % 1 : 0.5;
        ctx.strokeStyle = `rgba(${cr},${cg},${cb},${(1 - k) * (0.12 + shown * 0.35)})`;
        ctx.lineWidth = dpr;
        ctx.beginPath();
        ctx.arc(c, c, R * (0.45 + k * 0.55), 0, TAU);
        ctx.stroke();
      }
      // Motes
      for (const p of motes) {
        const ang = p.a + spin * p.speed;
        const wob = 1 + shown * 0.25 * Math.sin(ang * 3 + now / 200);
        const x = c + Math.cos(ang) * p.r * R * wob;
        const y = c + Math.sin(ang) * p.r * R * wob * (0.55 + 0.45 * Math.abs(p.z));
        const depth = 0.55 + 0.45 * Math.sin(ang);
        const white = p.tone > 0.8 ? 255 : p.tone > 0.45 ? 200 : cb;
        ctx.fillStyle = `rgba(${p.tone > 0.8 ? 255 : cr},${p.tone > 0.45 ? Math.min(255, cg + 40) : cg},${white},${0.35 + depth * 0.55})`;
        ctx.beginPath();
        ctx.arc(x, y, p.size * dpr * (0.7 + depth * 0.5), 0, TAU);
        ctx.fill();
      }
    };

    if (!moving) {
      draw(performance.now());
      return;
    }
    let raf = requestAnimationFrame(function loop(now) {
      draw(now);
      raf = requestAnimationFrame(loop);
    });
    return () => cancelAnimationFrame(raf);
  }, [moving, size, useImage, useLive2d]);

  const [r, g, b] = HUE[mood];
  if (useLive2d && framing === "full") {
    const h = height ?? size;
    return (
      <div className="relative shrink-0" style={{ width: size, height: h }}>
        <Suspense fallback={null}>
          <Live2DCanvas
            key={`${avatar}|${cubismCoreUrl ?? ""}|${size}|${h}|full`}
            src={avatar}
            coreUrl={cubismCoreUrl ?? ""}
            mood={mood}
            level={level}
            width={size}
            height={h}
            framing="full"
            hitRef={hitRef}
            reactionTick={reactionTick}
            expression={expression}
            dragging={dragging}
            onError={(err) => {
              console.error("[Live2D] Falling back to orb:", avatar, err);
              setLive2dFailed(true);
            }}
          />
        </Suspense>
      </div>
    );
  }
  if (useLive2d) {
    return (
      <div className="relative shrink-0" style={{ width: size, height: size }}>
        <div
          ref={ring}
          className="size-full overflow-hidden rounded-full bg-ink/60 transition-transform duration-100"
          style={{ border: `2px solid rgba(${r},${g},${b},0.8)` }}
        >
          <Suspense fallback={null}>
            <Live2DCanvas
              key={`${avatar}|${cubismCoreUrl ?? ""}|${size}`}
              src={avatar}
              coreUrl={cubismCoreUrl ?? ""}
              mood={mood}
              level={level}
              size={size - 4}
              framing="bust"
              reactionTick={reactionTick}
              expression={expression}
              onError={(err) => {
                console.error("[Live2D] Falling back to orb:", avatar, err);
                setLive2dFailed(true);
              }}
            />
          </Suspense>
        </div>
      </div>
    );
  }
  if (useImage) {
    return (
      <div className="relative shrink-0" style={{ width: size, height: size }}>
        <div
          ref={ring}
          className="size-full overflow-hidden rounded-full bg-ink/60 transition-transform duration-100"
          style={{ border: `2px solid rgba(${r},${g},${b},0.8)` }}
        >
          <img src={avatar} alt="" draggable={false} className="size-full object-cover" />
        </div>
      </div>
    );
  }
  return (
    <canvas
      ref={canvas}
      aria-hidden
      className="shrink-0"
      style={{ width: size, height: size }}
    />
  );
}
