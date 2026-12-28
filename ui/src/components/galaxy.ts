/**
 * The hub's renderer: plain Canvas 2D, no React, no libraries.
 * Level 1 is the galaxy of servers, level 2 the AIs of one server; a camera
 * flies between the two. Bodies are clouds of points turning in 3D. Glows are
 * pre-rendered sprites, because `shadowBlur` would be far too slow.
 */
import { place, type Body, type Orbiter, type Spec, type SystemBody } from "./orbits";

export interface Scene {
  width: number;
  height: number;
  /** The Main Host first. */
  servers: Body[];
  /** The server last zoomed into, and its AIs. */
  serverId: string | null;
  system: SystemBody | null;
}

/** How one level is shown: screen = level * scale + (x, y). */
export interface View {
  x: number;
  y: number;
  scale: number;
  opacity: number;
}

interface Hooks {
  /** Where each orbiting AI is, every time that changes. */
  onPlace: (id: string, x: number, y: number) => void;
  onCamera: (galaxy: View, system: View) => void;
}

const TAU = Math.PI * 2;
const MUTED = "#64748b";
/** Skips frames on 120 Hz displays. */
const MIN_FRAME_MS = 12;
const ZOOM_S = 0.75;
/** How far the camera flies into a server, and how small its AIs start out. */
const ZOOM_IN = 5;
const ZOOM_FROM = 0.18;
const STRANDS = 7;
/** A body at work turns this many times faster than an idle one. */
const BUSY_SPIN = 3.5;
/** Ripples around a body at work, and the seconds each takes to fade out. */
const RIPPLES = 3;
const RIPPLE_S = 3.6;

interface Point {
  x: number;
  y: number;
}

const clamp01 = (v: number) => Math.max(0, Math.min(1, v));
const smooth = (v: number) => {
  const u = clamp01(v);
  return u * u * (3 - 2 * u);
};
const mixed = (a: number, b: number, k: number) => a + (b - a) * k;
/** An even share of a particle budget. */
const share = (total: number, n: number, min: number, max: number) =>
  Math.max(min, Math.min(max, Math.floor(total / Math.max(n, 1))));
/** Stable pseudo-random number in 0..1. */
const noise = (i: number) => {
  const v = Math.sin(i * 127.1 + 11.7) * 43758.5453;
  return v - Math.floor(v);
};
/** Roughly normal, within -1..1. */
const spread = (i: number) => (noise(i) + noise(i + 4001) + noise(i + 8002)) / 1.5 - 1;
const along = (a: number, b: number, c: number, u: number) =>
  (1 - u) * (1 - u) * a + 2 * (1 - u) * u * b + u * u * c;

// ----------------------------------------------------------------- colours

type Rgb = [number, number, number];
const WHITE: Rgb = [255, 255, 255];

const scratch = document.createElement("canvas").getContext("2d")!;
function parse(color: string): Rgb {
  // The canvas normalizes any CSS colour to #rrggbb.
  scratch.fillStyle = MUTED;
  scratch.fillStyle = color;
  const hex = String(scratch.fillStyle);
  const n = parseInt(hex.startsWith("#") ? hex.slice(1) : MUTED.slice(1), 16);
  return [n >> 16, (n >> 8) & 255, n & 255];
}
const mix = (a: Rgb, b: Rgb, k: number) => a.map((v, i) => v + (b[i]! - v) * k) as Rgb;
const rgba = (c: Rgb, alpha = 1) => `rgba(${c.map(Math.round).join(", ")}, ${alpha})`;

/** Its own colour, a lighter one and a nearly white one. */
const MAX_TINTS = 64;
const tintsOf = new Map<string, string[]>();
function tints(color: string): string[] {
  let found = tintsOf.get(color);
  if (!found) {
    if (tintsOf.size >= MAX_TINTS) {
      const oldest = tintsOf.keys().next().value;
      if (oldest !== undefined) tintsOf.delete(oldest);
    }
    const rgb = parse(color);
    found = [0, 0.4, 0.8].map((k) => rgba(mix(rgb, WHITE, k)));
    tintsOf.set(color, found);
  }
  return found;
}

// ----------------------------------------------------------------- sprites

const MAX_SPRITES = 256;
const sprites = new Map<string, HTMLCanvasElement>();
/** A radial gradient; `stops` are [offset, whiteness, alpha]. */
function radial(kind: string, color: string, size: number, stops: [number, number, number][]) {
  const key = `${kind} ${color}`;
  const cached = sprites.get(key);
  if (cached) return cached;
  if (sprites.size >= MAX_SPRITES) {
    const oldest = sprites.keys().next().value;
    if (oldest !== undefined) sprites.delete(oldest);
  }
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = size;
  const ctx = canvas.getContext("2d")!;
  const rgb = parse(color);
  const half = size / 2;
  const gradient = ctx.createRadialGradient(half, half, 0, half, half, half);
  for (const [at, white, alpha] of stops) {
    gradient.addColorStop(at, rgba(mix(rgb, WHITE, white), alpha));
  }
  ctx.fillStyle = gradient;
  ctx.fillRect(0, 0, size, size);
  sprites.set(key, canvas);
  return canvas;
}
/** One bright particle. */
const spark = (color: string) =>
  radial("spark", color, 48, [
    [0, 1, 1],
    [0.12, 0.6, 0.9],
    [0.3, 0, 0.32],
    [1, 0, 0],
  ]);
/** A round speck, for particles big enough to look square otherwise. */
const speck = (color: string) =>
  radial("speck", color, 16, [
    [0, 0.3, 1],
    [0.45, 0, 0.9],
    [1, 0, 0],
  ]);
/** Soft light around a body. */
const halo = (color: string) =>
  radial("halo", color, 256, [
    [0, 0.1, 0.6],
    [0.2, 0, 0.34],
    [0.45, 0, 0.12],
    [0.72, 0, 0.03],
    [1, 0, 0],
  ]);
/** The luminous heart of a main AI. */
const heart = (color: string) =>
  radial("heart", color, 256, [
    [0, 0.92, 0.95],
    [0.16, 0.7, 0.7],
    [0.4, 0.25, 0.34],
    [0.7, 0, 0.1],
    [1, 0, 0],
  ]);
/** Light that gathers along a circle at half the sprite's radius. */
const ringGlow = (color: string) =>
  radial("ring", color, 512, [
    [0, 0, 0.05],
    [0.32, 0, 0.06],
    [0.47, 0.15, 0.36],
    [0.52, 0.15, 0.36],
    [0.7, 0, 0.09],
    [1, 0, 0],
  ]);

// ------------------------------------------------------------------ clouds

interface Mote {
  x: number;
  y: number;
  z: number;
  size: number;
  /** Index into `tints`. */
  tint: number;
  /** Relative turning speed, so the cloud swirls instead of turning rigidly. */
  speed: number;
}

/** Mostly a thin shell, with the rest thickening towards the middle. */
function makeCloud(count: number, shell: number, halo: number): Mote[] {
  return Array.from({ length: count }, (_, i) => {
    // Golden-angle directions are even, so small clouds have no holes.
    const y = 1 - (2 * (i + 0.5)) / count;
    const a = i * 2.39996;
    const flat = Math.sqrt(1 - y * y);
    const kind = noise(i + 31);
    const d =
      kind < shell
        ? 1 + spread(i + 77) * 0.07
        : kind < shell + halo
          ? 1.05 + noise(i + 91) ** 2.5 * 0.75
          : 0.12 + 0.85 * noise(i + 55) ** 0.8;
    return {
      x: Math.cos(a) * flat * d,
      y: y * d,
      z: Math.sin(a) * flat * d,
      size: 0.6 + noise(i + 121) ** 5 * 1.5,
      tint: noise(i + 151) < 0.5 ? 0 : noise(i + 171) < 0.7 ? 1 : 2,
      speed: 0.75 + 0.5 * (1 - Math.min(d, 1)) + 0.12 * noise(i + 191),
    };
  }).sort((a, b) => a.tint - b.tint);
}
const MAX_CLOUDS = 32;
const clouds = new Map<string, Mote[]>();
function cloud(count: number, shell: number, halo: number): Mote[] {
  const key = `${count} ${shell} ${halo}`;
  let found = clouds.get(key);
  if (!found) {
    if (clouds.size >= MAX_CLOUDS) {
      const oldest = clouds.keys().next().value;
      if (oldest !== undefined) clouds.delete(oldest);
    }
    clouds.set(key, (found = makeCloud(count, shell, halo)));
  }
  return found;
}

/** The Main Host: dust in a band around an empty middle that holds its name. */
/** Particles for the highest density; lower ones show the first part by `rank`. */
const MAX_DENSITY = 1.6;
const RING_SIZE = 1100;
const RING = Array.from({ length: RING_SIZE * MAX_DENSITY }, (_, i) => {
  const stray = i % 7 === 0;
  return {
    rank: i,
    angle: noise(i + 11) * TAU,
    d: stray ? 1.06 + noise(i + 41) ** 2 * 0.5 : 1 + spread(i + 61) * 0.13,
    size: 0.6 + noise(i + 81) ** 5 * 1.7,
    speed: (stray ? 0.03 : 0.07) + 0.06 * noise(i + 101),
    phase: noise(i + 131) * TAU,
    alpha: stray ? 0.4 : 0.9,
    tint: noise(i + 161) < 0.5 ? 0 : noise(i + 181) < 0.65 ? 1 : 2,
  };
}).sort((a, b) => a.tint - b.tint);

const STAR_COUNT = 170;
const STARS = Array.from({ length: STAR_COUNT * MAX_DENSITY }, (_, i) => ({
  x: noise(i),
  y: noise(i + 500),
  size: 0.6 + noise(i + 900) ** 4 * 1.2,
  speed: 0.3 + noise(i + 1300),
  phase: noise(i + 1700) * TAU,
}));

// --------------------------------------------------------------- filaments

interface Strand {
  from: Point;
  bend: Point;
  to: Point;
}
/** The nerve between a server and the Main Host. */
interface Nerve {
  from: Body;
  stroke: CanvasGradient | string;
  strands: Strand[];
  /** Unit normal, for the slow sway. */
  nx: number;
  ny: number;
  seed: number;
}

// ---------------------------------------------------------------- renderer

export function createGalaxy(canvas: HTMLCanvasElement, { onPlace, onCamera }: Hooks) {
  const ctx = canvas.getContext("2d")!;
  /** Already after the system's wish; see `useMotion`. */
  let motion = true;
  /** One still picture instead of an animation. */
  const still = () => !motion;
  /** Particles relative to the normal amount. */
  let density = 1;
  let ring = RING.filter((m) => m.rank < RING_SIZE);
  let scene: Scene | undefined;
  let nerves: Nerve[] = [];
  let active: ReadonlySet<string> = new Set();
  /** Eased 0..1 activity per server and AI, so light fades in and out. */
  const energy = new Map<string, number>();
  /**
   * Extra seconds of turning per body, gathered while it works. Adding up time
   * instead of scaling it lets the speed change without moving any particle.
   */
  const spins = new Map<string, { boost: number; extra: number }>();
  /** Every body of the scene once; a server without AIs is on both levels. */
  let members: Spec[] = [];
  /** Seconds of orbiting so far; stands still while held. */
  let clock = 0;
  let drift = 1;
  let held = false;
  let frozen = false;
  let paused = false;
  /** 0 on the galaxy, 1 on a server's AIs, in between while the camera flies. */
  let zoom = 0;
  let zoomTo = 0;
  let frame = 0;
  let last = 0;
  /** Opacity of the level being drawn. */
  let fade = 1;

  const tone = (body: { color: string; offline: boolean }) => (body.offline ? MUTED : body.color);
  const scaled = (count: number) => Math.round(count * density);
  const power = (id: string) => energy.get(id) ?? 0;
  const spun = (id: string, t: number) => t + (spins.get(id)?.extra ?? 0);
  /** Slow swell of a working body's light, -1..1. */
  const beat = (t: number) => Math.sin((t * TAU * 1.5) / RIPPLE_S);
  const see = (alpha: number) => {
    ctx.globalAlpha = clamp01(alpha) * fade;
  };
  const dot = (image: HTMLCanvasElement, x: number, y: number, size: number, alpha: number) => {
    see(alpha);
    ctx.drawImage(image, x - size / 2, y - size / 2, size, size);
  };
  /** One particle in the current fill style, which must be `color`. */
  const grain = (color: string, x: number, y: number, size: number) => {
    if (size < 1.3) ctx.fillRect(x - size / 2, y - size / 2, size, size);
    else ctx.drawImage(speck(color), x - size * 0.8, y - size * 0.8, size * 1.6, size * 1.6);
  };
  const circle = (x: number, y: number, r: number) => {
    ctx.beginPath();
    ctx.arc(x, y, r, 0, TAU);
    ctx.stroke();
  };

  function connect(from: Body, index: number): Nerve {
    const core = scene!.servers[0]!;
    const toCore = Math.atan2(core.y - from.y, core.x - from.x);
    const length = Math.hypot(core.x - from.x, core.y - from.y);
    const nx = -Math.sin(toCore);
    const ny = Math.cos(toCore);
    let stroke: CanvasGradient | string = MUTED;
    if (!from.offline) {
      stroke = ctx.createLinearGradient(from.x, from.y, core.x, core.y);
      stroke.addColorStop(0, from.color);
      stroke.addColorStop(1, tone(core));
    }
    // Fibres fan out at both ends and bundle up in between, like an optic nerve.
    const strands = Array.from({ length: STRANDS }, (_, i): Strand => {
      const side = (i / (STRANDS - 1)) * 2 - 1;
      const start = toCore + side * 1.05;
      const end = toCore + Math.PI - side * 0.62;
      const bend = (0.1 + (noise(index * 10 + i) - 0.5) * 0.1) * length;
      return {
        from: { x: from.x + Math.cos(start) * from.r, y: from.y + Math.sin(start) * from.r },
        bend: { x: (from.x + core.x) / 2 + nx * bend, y: (from.y + core.y) / 2 + ny * bend },
        to: { x: core.x + Math.cos(end) * core.r, y: core.y + Math.sin(end) * core.r },
      };
    });
    return { from, stroke, strands, nx, ny, seed: index * 7.3 };
  }

  function drawStars(t: number) {
    const { width, height } = scene!;
    ctx.fillStyle = "#c8dcf5";
    for (const s of STARS.slice(0, STAR_COUNT * density)) {
      ctx.globalAlpha = 0.1 + 0.2 * (1 + Math.sin(t * s.speed + s.phase));
      ctx.fillRect(s.x * width, s.y * height, s.size, s.size);
    }
  }

  function drawCloud(
    motes: Mote[],
    body: Point & { r: number },
    color: string,
    turn: number,
    lean: number,
    alpha: number,
  ) {
    const palette = tints(color);
    const c = Math.cos(lean);
    const s = Math.sin(lean);
    let tint = -1;
    for (const m of motes) {
      if (m.tint !== tint) {
        tint = m.tint;
        ctx.fillStyle = palette[tint]!;
      }
      const a = turn * m.speed;
      const x = m.x * Math.cos(a) + m.z * Math.sin(a);
      const z = m.z * Math.cos(a) - m.x * Math.sin(a);
      const y = m.y * c - z * s;
      const near = clamp01((m.y * s + z * c + 1) / 2);
      const size = m.size * (0.7 + 0.6 * near);
      see(alpha * (0.14 + 0.86 * near * near));
      grain(palette[tint]!, body.x + x * body.r, body.y + y * body.r, size);
    }
  }

  /** Sparks with short tails running along `at`, most of them towards u = 1. */
  function drawPulses(
    at: (strand: number, u: number) => Point,
    there: string,
    back: string,
    count: number,
    size: number,
    t: number,
    e: number,
  ) {
    ctx.lineCap = "round";
    ctx.lineWidth = size * 0.1;
    for (let i = 0; i < count; i++) {
      const returning = i % 4 === 3;
      const q = (i / count + t * (0.3 + noise(i + 70) * 0.25)) % 1;
      // Eases in and out, so sparks leave one body and settle into the other.
      const spot = (v: number) => {
        const u = smooth(v);
        return at(i, returning ? 1 - u : u);
      };
      const head = spot(q);
      const tail = spot(Math.max(0, q - 0.06));
      const alpha = e * Math.min(1, q * 8, (1 - q) * 8);
      const color = returning ? back : there;
      ctx.strokeStyle = color;
      see(alpha * 0.6);
      ctx.beginPath();
      ctx.moveTo(tail.x, tail.y);
      ctx.lineTo(head.x, head.y);
      ctx.stroke();
      dot(spark(color), head.x, head.y, size * (0.8 + 0.5 * noise(i + 5)), alpha);
    }
  }

  function drawNerve({ from, stroke, strands, nx, ny, seed }: Nerve, t: number) {
    ctx.strokeStyle = stroke;
    if (from.offline) {
      // Two faint fibres, broken in the middle.
      ctx.strokeStyle = "#94a3b8";
      ctx.lineWidth = 0.9;
      ctx.setLineDash([2, 5]);
      for (const i of [2, 4]) {
        const s = strands[i]!;
        for (const a of [0, 0.62]) {
          see(0.5);
          ctx.beginPath();
          for (let k = 0; k <= 8; k++) {
            const u = a + (0.38 * k) / 8;
            ctx.lineTo(along(s.from.x, s.bend.x, s.to.x, u), along(s.from.y, s.bend.y, s.to.y, u));
          }
          ctx.stroke();
        }
      }
      ctx.setLineDash([]);
      return;
    }

    const e = power(from.id);
    const sway = (i: number) => Math.sin(t * 0.45 + i * 1.7 + seed) * 5;
    const at = (i: number, u: number): Point => {
      const s = strands[i % STRANDS]!;
      const w = sway(i % STRANDS);
      return {
        x: along(s.from.x, s.bend.x + nx * w, s.to.x, u),
        y: along(s.from.y, s.bend.y + ny * w, s.to.y, u),
      };
    };
    strands.forEach((s, i) => {
      const w = sway(i);
      ctx.lineWidth = i % 3 ? 0.55 : 0.9;
      see(0.2 + 0.06 * Math.sin(t * 0.8 + i + seed) + 0.3 * e);
      ctx.beginPath();
      ctx.moveTo(s.from.x, s.from.y);
      ctx.quadraticCurveTo(s.bend.x + nx * w, s.bend.y + ny * w, s.to.x, s.to.y);
      ctx.stroke();
    });
    // Dust resting on the fibres.
    const own = tints(from.color);
    const dust = scaled(share(260, nerves.length, 14, 64));
    for (let i = 0; i < dust; i++) {
      const u = (noise(i + seed) + t * (0.008 + 0.018 * noise(i + 9))) % 1;
      const p = at(i, u);
      const size = 0.9 + 1.3 * noise(i + 3) ** 2;
      ctx.fillStyle = own[i % 3]!;
      see(Math.sin(u * Math.PI) * (0.5 + 0.4 * Math.sin(t * 1.8 + i * 2.4)));
      ctx.fillRect(p.x - size / 2, p.y - size / 2, size, size);
    }
    // u runs towards the Main Host, so its orders are the returning sparks.
    const pulses = share(110, nerves.length, 7, 22);
    if (e > 0.02) drawPulses(at, from.color, tone(scene!.servers[0]!), pulses, 12, t, e);
  }

  /** Thin rings that leave a working body at `from` and dissolve by `to`. */
  function drawRipples(x: number, y: number, from: number, to: number, color: string, t: number, e: number) {
    if (e < 0.02) return;
    ctx.strokeStyle = color;
    for (let i = 0; i < RIPPLES; i++) {
      const q = (t / RIPPLE_S + i / RIPPLES) % 1;
      const left = 1 - q;
      ctx.lineWidth = 0.5 + 0.9 * left;
      see(0.42 * e * Math.min(1, q * 6) * left * left);
      circle(x, y, mixed(from, to, 1 - left * left));
    }
  }

  /** The Main Host, and any server that has no AI to show. */
  function drawRing(body: Body, t: number) {
    const { x, y, r, offline } = body;
    const color = tone(body);
    const e = power(body.id);
    const dim = offline ? 0.4 : 1;
    const breath = Math.sin(t * 0.9);
    const turned = spun(body.id, t);
    const swell = e * beat(t);
    dot(halo(color), x, y, r * (6.4 + 0.25 * swell), (0.26 + 0.18 * e + 0.05 * swell) * dim);
    dot(ringGlow(color), x, y, r * 4, (0.62 + 0.06 * breath + 0.28 * e + 0.06 * swell) * dim);
    drawRipples(x, y, r * 1.34, r * 2.05, color, t, e);

    const palette = tints(color);
    let tint = -1;
    for (const m of ring) {
      if (m.tint !== tint) {
        tint = m.tint;
        ctx.fillStyle = palette[tint]!;
      }
      const a = m.angle + turned * m.speed * (offline ? 0.3 : 1);
      const d = r * (m.d + 0.025 * Math.sin(a * 3 + t * 0.6) + 0.02 * Math.sin(t * 0.8 + m.phase));
      see(m.alpha * (0.62 + 0.38 * Math.sin(t * 1.3 + m.phase)) * dim);
      grain(palette[tint]!, x + Math.cos(a) * d, y + Math.sin(a) * d, m.size);
    }
    ctx.strokeStyle = color;
    ctx.lineWidth = 0.6;
    see(0.34 * dim);
    circle(x, y, r * 0.84);
    see(0.14 * dim);
    circle(x, y, r * 1.34);
    if (offline) return;
    // A few brighter motes lead the stream.
    for (let i = 0; i < 9; i++) {
      const a = noise(i + 300) * TAU + turned * (0.16 + 0.08 * noise(i + 320));
      const d = r * (1 + spread(i + 340) * 0.06);
      dot(spark(color), x + Math.cos(a) * d, y + Math.sin(a) * d, 7 + 7 * noise(i + 360), 0.55 + 0.45 * e);
    }
  }

  /** A server seen from afar, or an AI in orbit. */
  function drawOrb(body: Body, motes: Mote[], seed: number, t: number) {
    const { x, y, r, offline } = body;
    const color = tone(body);
    const e = power(body.id);
    const dim = offline ? 0.42 : 1;
    const swell = e * beat(t);
    const glow = 0.5 + 0.05 * Math.sin(t * 1.1 + seed) + 0.34 * e + 0.08 * swell;
    dot(halo(color), x, y, r * (5.2 + 0.3 * swell), glow * dim);
    dot(heart(color), x, y, r * (1.5 + 0.3 * e), (0.5 + 0.35 * e) * dim);
    drawCloud(motes, body, color, seed + spun(body.id, t) * (offline ? 0.05 : 0.22), 0.45, dim);
    ctx.strokeStyle = color;
    ctx.lineWidth = 0.6;
    see((0.22 + 0.4 * e) * dim);
    circle(x, y, r * 1.22);
    drawRipples(x, y, r * 1.22, r * 2.3, color, t, e);
  }

  function drawMainAi(sun: Body, t: number) {
    const { x, y, r, offline } = sun;
    const color = tone(sun);
    const e = power(sun.id);
    const dim = offline ? 0.4 : 1;
    const breath = Math.sin(t * 0.9);
    const swell = e * beat(t);
    dot(halo(color), x, y, r * (9 + 0.2 * breath + 0.3 * swell), (0.42 + 0.2 * e + 0.05 * swell) * dim);
    dot(halo(color), x, y, r * 4.6, (0.52 + 0.16 * e + 0.05 * swell) * dim);
    dot(heart(color), x, y, r * (2.1 + 0.06 * breath + 0.15 * e), (0.66 + 0.12 * e) * dim);
    drawRipples(x, y, r * 1.2, r * 2.2, color, t, e);
    const turn = spun(sun.id, t) * (offline ? 0.04 : 0.2);
    // Two clouds leaning opposite ways swirl through each other.
    drawCloud(cloud(scaled(1150), 0.42, 0.24), sun, color, turn, 0.5, dim);
    const inner = { x, y, r: r * 0.7 };
    drawCloud(cloud(scaled(520), 0.35, 0), inner, color, -turn * 1.6, -0.6, 0.9 * dim);
  }

  function drawOrbits({ sun, orbit, planets }: SystemBody, placed: ReturnType<typeof place>[]) {
    ctx.lineCap = "butt";
    ctx.strokeStyle = "#a9c3da";
    ctx.lineWidth = 0.6;
    for (const track of new Set(planets.map((p) => p.track))) {
      see(sun.offline ? 0.12 : 0.2);
      ctx.beginPath();
      ctx.ellipse(sun.x, sun.y, orbit.x * track, orbit.y * track, 0, 0, TAU);
      ctx.stroke();
    }
    planets.forEach((p, i) => {
      if (p.offline) return;
      const { angle } = placed[i]!;
      const bend = p.track * Math.hypot(orbit.x * Math.sin(angle), orbit.y * Math.cos(angle));
      const edge = angle - (p.r * 1.22) / bend;
      // The stretch just travelled glows in the AI's colour.
      ctx.strokeStyle = p.color;
      ctx.lineWidth = 1;
      for (let k = 0; k < 12; k++) {
        see(0.6 * (1 - k / 12) ** 1.6);
        ctx.beginPath();
        const end = edge - k * 0.07;
        ctx.ellipse(sun.x, sun.y, orbit.x * p.track, orbit.y * p.track, 0, end - 0.07, end);
        ctx.stroke();
      }
    });
  }

  function drawLink(sun: Body, p: Orbiter, to: Point, index: number, count: number, t: number) {
    if (p.offline) return;
    const e = power(p.id);
    const angle = Math.atan2(to.y - sun.y, to.x - sun.x);
    const length = Math.hypot(to.x - sun.x, to.y - sun.y);
    const nx = -Math.sin(angle);
    const ny = Math.cos(angle);
    const fibres = 5;
    // Like the nerves between servers: fanned out at both ends, bundled in between.
    const at = (i: number, u: number): Point => {
      const side = (i % fibres) / 2 - 1;
      const fan = side * (sun.r * 0.5 * (1 - u) ** 3 + p.r * 0.7 * u ** 3 + 2);
      const bow = length * 0.07 + side * 4 + Math.sin(t * 0.6 + side * 2 + index) * 4;
      const start = sun.r * (1.06 - 0.14 * side * side);
      const end = length - p.r * (1.1 - 0.3 * side * side);
      const reach = start + (end - start) * u;
      const off = fan + Math.sin(u * Math.PI) * bow;
      return {
        x: sun.x + Math.cos(angle) * reach + nx * off,
        y: sun.y + Math.sin(angle) * reach + ny * off,
      };
    };
    const stroke = ctx.createLinearGradient(sun.x, sun.y, to.x, to.y);
    stroke.addColorStop(0, tone(sun));
    stroke.addColorStop(1, p.color);
    ctx.strokeStyle = stroke;
    for (let i = 0; i < fibres; i++) {
      ctx.lineWidth = 0.6 + 0.2 * e;
      see(0.22 + 0.3 * e);
      ctx.beginPath();
      for (let k = 0; k <= 14; k++) {
        const point = at(i, k / 14);
        ctx.lineTo(point.x, point.y);
      }
      ctx.stroke();
    }
    const own = tints(p.color);
    for (let i = 0; i < 12; i++) {
      const u = (noise(i + index * 17) + t * 0.025 * (0.5 + noise(i + 9))) % 1;
      const point = at(i, u);
      const size = 0.9 + 1.1 * noise(i + 3);
      ctx.fillStyle = own[i % 3]!;
      see(Math.sin(u * Math.PI) * 0.6);
      ctx.fillRect(point.x - size / 2, point.y - size / 2, size, size);
    }
    if (e > 0.02) drawPulses(at, tone(sun), p.color, count, 12, t, e);
  }

  function drawGalaxy(t: number) {
    const [main, ...others] = scene!.servers;
    for (const nerve of nerves) drawNerve(nerve, t);
    const motes = cloud(scaled(share(1800, others.length, 140, 480)), 0.5, 0.2);
    others.forEach((server, i) => drawOrb(server, motes, i * 2.3 + 1, t));
    if (main) drawRing(main, t);
  }

  function drawSystem(system: SystemBody, t: number) {
    const { sun, planets } = system;
    const placed = planets.map((p) => place(system, p, clock));
    drawOrbits(system, placed);
    const lit = planets.filter((p) => power(p.id) > 0.02).length;
    planets.forEach((p, i) => drawLink(sun, p, placed[i]!, i, share(90, lit, 6, 18), t));
    // A server without AIs shows its own core instead.
    if (sun.id === scene!.serverId) drawRing(sun, t);
    else drawMainAi(sun, t);
    const motes = cloud(scaled(share(1300, planets.length, 100, 260)), 0.55, 0.12);
    planets.forEach((p, i) => {
      const { x, y } = placed[i]!;
      drawOrb({ ...p, x, y }, motes, i * 1.9, t);
    });
  }

  function report() {
    const system = scene?.system;
    for (const p of system?.planets ?? []) {
      const { x, y } = place(system!, p, clock);
      onPlace(p.id, x, y);
    }
  }

  /** The server stays put on screen while it grows into its own AI system. */
  function camera(): [View, View] {
    const { servers, serverId, system } = scene!;
    const server = servers.find((s) => s.id === serverId);
    if (!server || !system) {
      return [
        { x: 0, y: 0, scale: 1, opacity: 1 },
        { x: 0, y: 0, scale: 1, opacity: 0 },
      ];
    }
    const z = zoom < 0.5 ? 4 * zoom ** 3 : 1 - (2 - 2 * zoom) ** 3 / 2;
    const { sun } = system;
    const x = mixed(server.x, sun.x, z);
    const y = mixed(server.y, sun.y, z);
    const out = ZOOM_IN ** z;
    const near = ZOOM_FROM ** (1 - z);
    return [
      { x: x - server.x * out, y: y - server.y * out, scale: out, opacity: 1 - smooth(z / 0.6) },
      { x: x - sun.x * near, y: y - sun.y * near, scale: near, opacity: smooth((z - 0.25) / 0.6) },
    ];
  }

  function draw(now: number, dt: number) {
    if (!scene) return;
    const t = now / 1000;
    const ease = still() ? 1 : 1 - Math.exp(-dt * 5);
    drift += ((held ? 0 : 1) - drift) * (1 - Math.exp(-dt * 8));
    if (!frozen && !still()) clock += dt * drift;
    if (still()) zoom = zoomTo;
    else if (zoom !== zoomTo) {
      const step = dt / ZOOM_S;
      zoom = zoomTo > zoom ? Math.min(zoomTo, zoom + step) : Math.max(zoomTo, zoom - step);
    }
    // Slower than the light, so a body gathers and loses speed like a flywheel.
    const inertia = 1 - Math.exp(-dt * 2.5);
    for (const { id, offline } of members) {
      const goal = active.has(id) && !offline ? 1 : 0;
      const before = power(id);
      energy.set(id, before + (goal - before) * ease);
      let spin = spins.get(id);
      if (!spin) spins.set(id, (spin = { boost: 0, extra: 0 }));
      spin.boost += (goal - spin.boost) * inertia;
      spin.extra += dt * (BUSY_SPIN - 1) * spin.boost;
    }
    report();

    ctx.globalCompositeOperation = "source-over";
    ctx.clearRect(0, 0, scene.width, scene.height);
    ctx.globalCompositeOperation = "lighter";
    drawStars(t);
    const views = camera();
    onCamera(...views);
    views.forEach((view, level) => {
      if (view.opacity <= 0.005) return;
      fade = view.opacity;
      ctx.save();
      ctx.translate(view.x, view.y);
      ctx.scale(view.scale, view.scale);
      if (level === 0) drawGalaxy(t);
      else drawSystem(scene!.system!, t);
      ctx.restore();
    });
    ctx.globalAlpha = 1;
  }

  const bodies = ({ servers, system }: Scene): Spec[] => [
    ...servers,
    ...(system ? [system.sun, ...system.planets] : []),
  ];

  function tick(now: number) {
    frame = requestAnimationFrame(tick);
    if (now - last < MIN_FRAME_MS) return;
    const dt = Math.min((now - last) / 1000, 0.1);
    last = now;
    draw(now, dt);
  }

  const paint = () => draw(still() ? 4000 : performance.now(), 0);

  /** Sizes the pixel buffer to the scene, or gives its memory back while nobody sees it. */
  function fit(): boolean {
    if (!scene) return false;
    const hidden = paused || document.hidden;
    const ratio = Math.min(window.devicePixelRatio || 1, 2);
    const width = hidden ? 1 : Math.round(scene.width * ratio);
    const height = hidden ? 1 : Math.round(scene.height * ratio);
    // Assigning a size clears the canvas, so only do it when it changed.
    if (canvas.width === width && canvas.height === height) return false;
    canvas.width = width;
    canvas.height = height;
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    return true;
  }

  /** Starts, stops, or (with reduced motion) paints one still frame. */
  function refresh() {
    cancelAnimationFrame(frame);
    frame = 0;
    const cleared = fit();
    if (paused || document.hidden || !scene) return;
    // Paint now, so coming back never shows an empty frame.
    if (cleared || still()) paint();
    if (still()) return;
    last = performance.now();
    frame = requestAnimationFrame(tick);
  }

  document.addEventListener("visibilitychange", refresh);

  return {
    setScene(next: Scene) {
      scene = next;
      fit();
      nerves = next.servers.slice(1).map(connect);
      const byId = new Map(bodies(next).map((b) => [b.id, b]));
      members = [...byId.values()];
      for (const id of energy.keys()) {
        if (byId.has(id)) continue;
        energy.delete(id);
        spins.delete(id);
      }
      // Paint now, so a resize never shows an empty frame.
      paint();
      if (!frame) refresh();
    },
    /** Flies into the scene's server, or back out to the galaxy. */
    setZoomed(value: boolean) {
      zoomTo = value ? 1 : 0;
      if (paused) zoom = zoomTo;
      if (paused || still()) paint();
    },
    /** Ids of the servers and AIs at work. */
    setActive(ids: ReadonlySet<string>) {
      active = ids;
      if (still()) refresh();
    },
    /** Lets the AIs coast to a stop, so one is easy to click. */
    setHeld(value: boolean) {
      held = value;
    },
    /** Stops the AIs at once, so a zoom can aim at one. */
    setFrozen(value: boolean) {
      frozen = value;
    },
    setLook(look: { density: number; motion: boolean }) {
      density = Math.min(look.density, MAX_DENSITY);
      motion = look.motion;
      ring = RING.filter((m) => m.rank < RING_SIZE * density);
      refresh();
    },
    setPaused(value: boolean) {
      if (paused === value) return;
      paused = value;
      if (paused && zoom !== zoomTo) {
        zoom = zoomTo;
        paint();
      }
      refresh();
    },
    clock: () => clock,
    destroy() {
      cancelAnimationFrame(frame);
      document.removeEventListener("visibilitychange", refresh);
    },
  };
}

export type Galaxy = ReturnType<typeof createGalaxy>;
