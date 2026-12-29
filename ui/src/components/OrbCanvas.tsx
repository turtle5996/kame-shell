import { lazy, Suspense, useEffect, useRef, useState } from "react";
import type { AvatarKind, OverlayFraming } from "../overlayProtocol";
import { EnergyCore } from "../energyCore";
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
  /** URL of an image or a Live2D .model3.json; the energy core when empty. */
  avatar?: string;
  avatarKind?: AvatarKind;
  cubismCoreUrl?: string;
  /** Set for a full-body Live2D character, to tell it from the empty space around. */
  hitRef?: HitRef;
}

const Live2DCanvas = lazy(() => import("./Live2DCanvas"));

const HUE: Record<OrbMood, [number, number, number]> = {
  idle: [90, 170, 255],
  connecting: [120, 190, 255],
  listening: [80, 200, 255],
  speaking: [150, 230, 255],
  thinking: [130, 160, 255],
  error: [248, 113, 113],
};

/** The energy core, or a character inside a glowing ring. */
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
    const core = new EnergyCore();
    let shown = 0;
    let t0 = performance.now();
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
      const [cr, cg, cb] = HUE[m];
      const pulse = moving ? 0.5 + 0.5 * Math.sin(now / (m === "connecting" ? 260 : 900)) : 0.5;

      if (ringEl) {
        const s = 1 + shown * 0.08 + pulse * 0.015;
        ringEl.style.transform = `scale(${s})`;
        ringEl.style.boxShadow = `0 0 ${6 + shown * 14}px ${1 + shown * 3}px rgba(${cr},${cg},${cb},${0.35 + shown * 0.4})`;
      }
      if (ctx) core.draw(ctx, { mood: m, level: raw, size, dpr, dt: moving ? dt : 0 });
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
    // Without motion there is no loop to notice a new mood.
  }, [moving, size, useImage, useLive2d, moving ? undefined : mood]);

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
