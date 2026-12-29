/** The default look of the voice character: a reactor-like core of light inside turning rings. */

import type { OrbMood } from "./components/OrbCanvas";

type Rgb = readonly [number, number, number];

interface Look {
  /** Rings and glow. */
  main: Rgb;
  /** The few details that stand out from them. */
  accent: Rgb;
  /** Turns of the rings, in radians per second. */
  spin: number;
}

const LOOKS: Record<OrbMood, Look> = {
  idle: { main: [56, 178, 232], accent: [150, 226, 255], spin: 0.22 },
  connecting: { main: [92, 160, 255], accent: [190, 218, 255], spin: 1.5 },
  listening: { main: [40, 214, 214], accent: [170, 255, 240], spin: 0.45 },
  speaking: { main: [86, 208, 255], accent: [255, 214, 140], spin: 0.8 },
  thinking: { main: [255, 176, 72], accent: [130, 220, 255], spin: 1.9 },
  error: { main: [248, 98, 98], accent: [255, 190, 180], spin: 0.08 },
};

const TAU = Math.PI * 2;
const BARS = 48;
const COILS = 10;
const SPARKS = 14;
/** Below this many CSS pixels fine lines only blur, so they are left out. */
const DETAILED = 56;

const css = ([r, g, b]: Rgb, alpha: number) =>
  `rgba(${Math.round(r)},${Math.round(g)},${Math.round(b)},${Math.max(0, Math.min(1, alpha))})`;

export interface Frame {
  mood: OrbMood;
  /** Loudness from 0 to 1. */
  level: number;
  /** Side in CSS pixels, and device pixels per CSS pixel. */
  size: number;
  dpr: number;
  /** Seconds since the last frame; 0 for a still picture. */
  dt: number;
}

/** Keeps what moves between frames, so that moods blend into each other. */
export class EnergyCore {
  private main = LOOKS.idle.main;
  private accent = LOOKS.idle.accent;
  private spin = LOOKS.idle.spin;
  private angle = 0;
  private clock = 0;
  private shown = 0;
  private fresh = true;

  draw(ctx: CanvasRenderingContext2D, { mood, level, size, dpr, dt }: Frame) {
    const look = LOOKS[mood];
    // A still picture, like the first one, has nothing to blend from.
    const blend = this.fresh || dt === 0 ? 1 : 1 - Math.exp(-dt * 5);
    this.fresh = false;
    const toward = (from: Rgb, to: Rgb): Rgb => [
      from[0] + (to[0] - from[0]) * blend,
      from[1] + (to[1] - from[1]) * blend,
      from[2] + (to[2] - from[2]) * blend,
    ];
    this.main = toward(this.main, look.main);
    this.accent = toward(this.accent, look.accent);
    this.spin += (look.spin - this.spin) * blend;
    this.angle += dt * this.spin;
    this.clock += dt;
    const heard = mood === "speaking" || mood === "listening" ? Math.max(0, Math.min(1, level)) : 0;
    this.shown += (heard - this.shown) * (dt === 0 ? 1 : 1 - Math.exp(-dt * (heard > this.shown ? 28 : 7)));

    const { main, accent, angle, clock, shown } = this;
    const c = (size * dpr) / 2;
    const R = c * 0.94;
    const detailed = size >= DETAILED;
    const breath = 0.5 + 0.5 * Math.sin(clock * (mood === "connecting" ? 5 : 1.7));
    const energy = Math.min(1, shown + breath * 0.18 + (mood === "thinking" ? 0.22 : 0));
    const line = (px: number) => Math.max(dpr * 0.75, R * px);

    const arc = (r: number, from: number, to: number, width: number, color: string) => {
      ctx.strokeStyle = color;
      ctx.lineWidth = width;
      ctx.beginPath();
      ctx.arc(c, c, r, from, to);
      ctx.stroke();
    };
    const disc = (r: number, stops: [number, string][]) => {
      const g = ctx.createRadialGradient(c, c, 0, c, c, r);
      for (const [at, color] of stops) g.addColorStop(at, color);
      ctx.fillStyle = g;
      ctx.beginPath();
      ctx.arc(c, c, r, 0, TAU);
      ctx.fill();
    };

    ctx.globalCompositeOperation = "source-over";
    ctx.lineCap = "butt";
    ctx.clearRect(0, 0, c * 2, c * 2);
    // Dark glass behind it all, so that light shows on any desktop.
    disc(R, [[0, "rgba(3,12,20,0.92)"], [0.82, "rgba(3,10,17,0.8)"], [1, "rgba(3,10,17,0)"]]);
    ctx.globalCompositeOperation = "lighter";
    disc(R, [[0, css(main, 0.34 + energy * 0.3)], [0.45, css(main, 0.1 + energy * 0.12)], [1, css(main, 0)]]);

    // Outer frame: a hairline with three brackets.
    arc(R * 0.93, 0, TAU, line(0.012), css(main, 0.28));
    for (let i = 0; i < 3; i++) {
      const at = angle * 0.5 + (i * TAU) / 3;
      arc(R * 0.93, at, at + 0.62, line(0.045), css(main, 0.9));
    }
    if (detailed) {
      for (let i = 0; i < 3; i++) {
        const at = angle * 0.5 + (i * TAU) / 3 + 0.74;
        arc(R * 0.93, at, at + 0.07, line(0.045), css(accent, 0.95));
      }
    }

    // The voice, as bars around the ring. Mirrored, so that it has no seam.
    if (detailed) {
      ctx.lineWidth = line(0.022);
      for (let i = 0; i < BARS; i++) {
        const k = Math.abs(i - BARS / 2);
        const wave =
          0.5 + 0.3 * Math.sin(k * 0.9 + clock * 9) + 0.2 * Math.sin(k * 1.7 - clock * 13);
        const length = R * (0.025 + shown * 0.13 * wave);
        const a = (i / BARS) * TAU + Math.PI / 2;
        const [x, y] = [Math.cos(a), Math.sin(a)];
        ctx.strokeStyle = css(shown > 0.05 ? accent : main, 0.35 + shown * 0.6 * wave);
        ctx.beginPath();
        ctx.moveTo(c + x * R * 0.72, c + y * R * 0.72);
        ctx.lineTo(c + x * (R * 0.72 + length), c + y * (R * 0.72 + length));
        ctx.stroke();
      }
    }

    // The coils of the reactor, turning against the frame. A light runs through them.
    const coil = TAU / COILS;
    const lit = (clock * (1.5 + this.spin * 3)) % COILS;
    for (let i = 0; i < COILS; i++) {
      const at = -angle * 0.7 + i * coil;
      const behind = (lit - i + COILS) % COILS;
      const glow = Math.max(0, 1 - behind / 4);
      arc(R * 0.57, at, at + coil * 0.68, R * 0.13, css(main, 0.24 + energy * 0.25 + glow * 0.4));
    }
    arc(R * 0.66, 0, TAU, line(0.012), css(main, 0.55));
    if (detailed) arc(R * 0.46, 0, TAU, line(0.012), css(main, 0.5));

    // A gyroscope of two tilted orbits, with a spark on each.
    if (detailed) {
      for (const [tilt, way] of [[0.5, 1], [-0.9, -1]] as const) {
        const turn = tilt + angle * 0.25 * way;
        const [rx, ry] = [R * 0.42, R * 0.15];
        ctx.strokeStyle = css(accent, 0.38);
        ctx.lineWidth = line(0.012);
        ctx.beginPath();
        ctx.ellipse(c, c, rx, ry, turn, 0, TAU);
        ctx.stroke();
        const a = angle * 2.2 * way;
        const [x, y] = [rx * Math.cos(a), ry * Math.sin(a)];
        ctx.fillStyle = css(accent, 1);
        ctx.beginPath();
        ctx.arc(
          c + x * Math.cos(turn) - y * Math.sin(turn),
          c + x * Math.sin(turn) + y * Math.cos(turn),
          line(0.026),
          0,
          TAU,
        );
        ctx.fill();
      }
      // Sparks that the core gives off.
      for (let i = 0; i < SPARKS; i++) {
        const age = (clock * (0.16 + shown * 0.1) + i / SPARKS) % 1;
        const a = i * 2.4 + angle * 0.3;
        const r = R * (0.2 + age * 0.66);
        ctx.fillStyle = css(accent, (1 - age) * (0.3 + energy * 0.6));
        ctx.beginPath();
        ctx.arc(c + Math.cos(a) * r, c + Math.sin(a) * r, line(0.012), 0, TAU);
        ctx.fill();
      }
    }

    // The core itself: white-hot, and larger the louder it is.
    const white = (v: number) => v + (255 - v) * 0.72;
    const core = R * (0.3 + shown * 0.12 + breath * 0.025);
    disc(core * 1.5, [[0, css(main, 0.75)], [0.5, css(main, 0.3)], [1, css(main, 0)]]);
    disc(core, [
      [0, "rgba(255,255,255,1)"],
      [0.32, css([white(main[0]), white(main[1]), white(main[2])], 0.95)],
      [0.68, css(main, 0.5)],
      [1, css(main, 0)],
    ]);
    ctx.globalCompositeOperation = "source-over";
  }
}
