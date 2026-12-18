/** Where everything on the hub sits. Pure geometry in CSS pixels. */

export interface Size {
  width: number;
  height: number;
}

export interface Spec {
  id: string;
  color: string;
  offline: boolean;
}

export interface Body extends Spec {
  x: number;
  y: number;
  r: number;
}

/** An AI in orbit; `place` says where it is. */
export interface Orbiter extends Spec {
  r: number;
  /** Size of this orbit relative to the outermost one. */
  track: number;
  /** Angle at clock 0. */
  phase: number;
}

export interface SystemBody {
  sun: Body;
  /** Semi-axes of the outermost orbit. */
  orbit: { x: number; y: number };
  planets: Orbiter[];
}

const TAU = Math.PI * 2;
/** Everything in orbit shares one angular speed, so two can never meet. */
const DRIFT = 0.03;
/** Text below each kind of body. */
export const SERVER_LABEL = { width: 132, height: 44 };
export const SUN_LABEL = { width: 168, height: 64 };
export const PLANET_LABEL = { width: 116, height: 46 };

const clamp = (v: number, min: number, max: number) => Math.max(min, Math.min(max, v));

/** Where an AI is when `clock` seconds of orbiting have passed. */
export function place({ sun, orbit }: SystemBody, planet: Orbiter, clock: number) {
  const angle = planet.phase + clock * DRIFT;
  return {
    x: sun.x + orbit.x * planet.track * Math.cos(angle),
    y: sun.y + orbit.y * planet.track * Math.sin(angle),
    angle,
  };
}

interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

const overlap = (a: Rect, b: Rect) =>
  a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height;

/** A body's disc and the text below it, as boxes. */
const boxes = (x: number, y: number, r: number, label: Size): Rect[] => [
  { x: x - r, y: y - r, width: r * 2, height: r * 2 },
  { x: x - label.width / 2, y: y + r, width: label.width, height: label.height },
];

const touches = (box: Rect, x: number, y: number, r: number) =>
  Math.hypot(
    Math.max(box.x - x, 0, x - box.x - box.width),
    Math.max(box.y - y, 0, y - box.y - box.height),
  ) < r;

/** No box of one group meets a box of another. */
const apart = (groups: Rect[][]) =>
  groups.every((own, i) =>
    groups.slice(i + 1).every((other) => !own.some((a) => other.some((b) => overlap(a, b)))),
  );

/** Level 1: the Main Host (first) in the middle, every other server around it. */
export function arrangeServers(specs: Spec[], { width, height }: Size): Body[] {
  const [first, ...rest] = specs;
  if (!first) return [];
  const main: Body = {
    ...first,
    x: width / 2,
    y: height / 2,
    r: clamp(Math.min(width * 0.14, height * 0.17), 72, 112),
  };
  const largest = clamp(Math.min(width, height) * 0.075, 26, 52);

  const attempt = (scale: number, inner: number, turn: number): Body[] => {
    const r = largest * scale;
    const y = height / 2 - r - SERVER_LABEL.height - 8;
    const x = Math.min(width / 2 - Math.max(r, SERVER_LABEL.width / 2) - 12, y * 1.75);
    return rest.map((spec, i) => {
      const angle = -0.42 + turn + (i / rest.length) * TAU;
      const track = i % 2 ? inner : 1;
      return {
        ...spec,
        r,
        x: main.x + x * track * Math.cos(angle),
        y: main.y + y * track * Math.sin(angle),
      };
    });
  };
  // In a crowded window the Main Host gives up some of its own room.
  for (const margin of [1.4, 1.1]) {
    if (margin < 1.4) main.r = 72;
    for (let scale = 1; scale > 0.35; scale -= 0.1) {
      let best: Body[] | undefined;
      let bestRoom = 0;
      // A little closer for every second server looks less like a clock face.
      for (const inner of [0.86, 1, 0.7]) {
        for (let step = 0; step < 12; step++) {
          const servers = attempt(scale, inner, (step / 12) * (TAU / rest.length));
          const groups = servers.map((s) => boxes(s.x, s.y, s.r * 1.22, SERVER_LABEL));
          if (groups.flat().some((b) => touches(b, main.x, main.y, main.r * margin))) continue;
          if (!apart(groups)) continue;
          // The longest filaments win, but not by a hair.
          const room = Math.min(...servers.map((s) => Math.hypot(s.x - main.x, s.y - main.y)));
          if (room > bestRoom + 12) [best, bestRoom] = [servers, room];
        }
        if (best) return [main, ...best];
      }
    }
  }
  return [main, ...attempt(0.4, 1, 0)];
}

/** True when nothing touches anywhere along one full revolution. */
function clear(system: SystemBody): boolean {
  const { sun, planets } = system;
  const centre = boxes(sun.x, sun.y, sun.r, SUN_LABEL);
  for (let step = 0; step < 48; step++) {
    const clock = ((step / 48) * TAU) / DRIFT;
    const placed = planets.map((p) => {
      const { x, y } = place(system, p, clock);
      return boxes(x, y, p.r * 1.15, PLANET_LABEL);
    });
    if (placed.flat().some((b) => touches(b, sun.x, sun.y, sun.r * 1.35))) return false;
    if (!apart([centre, ...placed])) return false;
  }
  return true;
}

/** Level 2: the largest bodies and the widest spread of orbits that stay clear of each other. */
export function arrangeSystem(sun: Spec, planets: Spec[], { width, height }: Size): SystemBody {
  const count = planets.length;
  const rings = Math.min(3, Math.ceil(count / 2));
  const largest = clamp(Math.min(width, height) * 0.115, 44, 84);

  const attempt = (scale: number, inner: number): SystemBody => {
    const r = 30 * scale;
    const y = Math.max(20, height / 2 - PLANET_LABEL.height / 2 - r * 1.15 - 10);
    // A wide right panel can leave the hub next to no width.
    const x = Math.max(20, Math.min(width / 2 - PLANET_LABEL.width / 2 - 10, y * 1.7));
    return {
      sun: {
        ...sun,
        x: width / 2,
        y: height / 2 - PLANET_LABEL.height / 2 + 2,
        r: largest * (0.5 + 0.5 * scale),
      },
      orbit: { x, y },
      planets: planets.map((p, i) => ({
        ...p,
        r,
        track: rings === 1 ? (inner + 1) / 2 : 1 - ((1 - inner) * (i % rings)) / (rings - 1),
        phase: (i / count) * TAU - 0.5,
      })),
    };
  };
  for (let scale = 1; scale > 0.45; scale -= 0.1) {
    for (const inner of [0.62, 0.7, 0.78, 0.86, 1]) {
      const system = attempt(scale, inner);
      if (clear(system)) return system;
    }
  }
  return attempt(0.5, 1);
}
