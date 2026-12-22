import { useEffect, useRef } from "react";
import { useMotion } from "../preferences";
import type { OverlayFraming } from "../overlayProtocol";
import type { OrbMood } from "./OrbCanvas";

interface Props {
  /** URL of the .model3.json. */
  src: string;
  coreUrl: string;
  mood: OrbMood;
  level?: number | (() => number);
  /** Square size; used when width and height are not given. */
  size?: number;
  width?: number;
  height?: number;
  /** "full" fits the whole body; "bust" frames face and shoulders. */
  framing?: OverlayFraming;
  /** Increment to make the character react (wave, laugh, surprise...). */
  reactionTick?: number;
  onError: (err: unknown) => void;
}

interface MotionDef {
  File?: string;
  file?: string;
  Name?: string;
}

/** The few parts of pixi-live2d-display used here. */
interface CoreModel {
  _model?: {
    drawables?: { renderOrders?: Int32Array };
    renderOrders?: Int32Array;
  };
  getParameterValueById(id: string): number;
  setParameterValueById(id: string, value: number, weight?: number): void;
  addParameterValueById(id: string, value: number, weight?: number): void;
}
interface InternalModel {
  coreModel: CoreModel;
  eyeBlink?: unknown;
  breath?: unknown;
  motionManager: {
    groups: { idle?: string };
    stopAllMotions(): void;
    definitions?: Record<string, MotionDef[] | undefined>;
    expressionManager?: { definitions?: MotionDef[]; resetExpression?(): void };
  };
  settings?: { expressions?: MotionDef[]; motions?: Record<string, MotionDef[] | undefined> };
  on(event: "beforeModelUpdate", fn: () => void): void;
}
interface Model {
  width: number;
  height: number;
  x: number;
  y: number;
  scale: { set(x: number, y?: number): void };
  anchor: { set(x: number, y?: number): void };
  internalModel: InternalModel;
  motion(group: string, index?: number, priority?: number): Promise<boolean>;
  expression(id?: string | number): Promise<boolean>;
  destroy(options?: unknown): void;
}
interface Live2DModule {
  Live2DModel: {
    from(url: string, options?: { autoInteract?: boolean }): Promise<Model>;
    registerTicker(ticker: unknown): void;
  };
}

let corePromise: Promise<void> | null = null;

/** Adds the Cubism Core runtime once; it is not shipped with the app. */
function loadCore(url: string): Promise<void> {
  const w = window as unknown as { Live2DCubismCore?: unknown };
  if (w.Live2DCubismCore) return Promise.resolve();
  if (!url) return Promise.reject(new Error("Cubism Core가 등록되지 않았습니다."));
  corePromise ??= new Promise<void>((resolve, reject) => {
    const script = document.createElement("script");
    script.src = url;
    script.async = true;
    script.onload = () => (w.Live2DCubismCore ? resolve() : reject(new Error("Cubism Core를 읽지 못했습니다.")));
    script.onerror = () => {
      script.remove();
      reject(new Error("Cubism Core를 불러오지 못했습니다."));
    };
    document.head.appendChild(script);
  }).catch((err: unknown) => {
    corePromise = null;
    throw err;
  });
  return corePromise;
}

const clamp01 = (v: number) => Math.max(0, Math.min(1, v));

interface VisibleBounds {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
  headX0: number;
  headX1: number;
}

/**
 * Renders the model once onto a tiny offscreen texture to find where its
 * opaque pixels actually live. Many Live2D models (like Zundamon) have large
 * transparent margins above the head or asymmetric props like a tail.
 */
function findVisibleBounds(app: import("pixi.js").Application, PIXI: typeof import("pixi.js"), m: Model): VisibleBounds | null {
  try {
    const probe = 128;
    const rawW = m.width;
    const rawH = m.height;
    if (!(rawW > 0 && rawH > 0)) return null;
    const fit = Math.min(probe / rawW, probe / rawH);
    const ox = (probe - rawW * fit) / 2;
    const oy = (probe - rawH * fit) / 2;
    m.anchor.set(0, 0);
    m.scale.set(fit);
    m.x = ox;
    m.y = oy;

    const rt = PIXI.RenderTexture.create({ width: probe, height: probe });
    app.renderer.render(m as unknown as import("pixi.js").DisplayObject, { renderTexture: rt, clear: true });
    const extract = (app.renderer as unknown as { extract?: { pixels(target: unknown): Uint8Array } }).extract;
    if (!extract) {
      rt.destroy(true);
      return null;
    }
    const pixels = extract.pixels(rt);
    rt.destroy(true);

    let minX = probe, minY = probe, maxX = -1, maxY = -1;
    for (let y = 0; y < probe; y++) {
      for (let x = 0; x < probe; x++) {
        if ((pixels[(y * probe + x) * 4 + 3] ?? 0) > 20) {
          if (x < minX) minX = x;
          if (x > maxX) maxX = x;
          if (y < minY) minY = y;
          if (y > maxY) maxY = y;
        }
      }
    }
    if (maxX < minX || maxY < minY) return null;

    // Measure horizontal center from the head/face band (top 40% of visible height).
    const bandEnd = Math.min(maxY, Math.round(minY + (maxY - minY) * 0.4));
    let headMinX = probe, headMaxX = -1;
    for (let y = minY; y <= bandEnd; y++) {
      for (let x = minX; x <= maxX; x++) {
        if ((pixels[(y * probe + x) * 4 + 3] ?? 0) > 20) {
          if (x < headMinX) headMinX = x;
          if (x > headMaxX) headMaxX = x;
        }
      }
    }
    const toFracX = (px: number) => clamp01((px - ox) / (rawW * fit));
    const toFracY = (py: number) => clamp01((py - oy) / (rawH * fit));
    return {
      x0: toFracX(minX),
      y0: toFracY(minY),
      x1: toFracX(maxX + 1),
      y1: toFracY(maxY + 1),
      headX0: toFracX(headMinX),
      headX1: toFracX(headMaxX + 1),
    };
  } catch (err) {
    console.warn("[Live2D] Failed to probe visible bounds:", err);
    return null;
  }
}

interface Entry {
  group: string;
  index: number;
  key: string;
}

const baseName = (d: MotionDef) => ((d.File ?? d.file ?? "").split("/").pop() ?? "").replace(/\.(motion3|exp3)\.json$/i, "");

function motionEntries(im: InternalModel): Entry[] {
  const defs = im.motionManager.definitions ?? im.settings?.motions ?? {};
  const out: Entry[] = [];
  for (const [group, list] of Object.entries(defs)) {
    (list ?? []).forEach((d, index) => out.push({ group, index, key: `${group} ${baseName(d)} ${d.Name ?? ""}` }));
  }
  return out;
}

function expressionEntries(im: InternalModel): Entry[] {
  const defs = im.motionManager.expressionManager?.definitions ?? im.settings?.expressions ?? [];
  return defs.map((d, index) => ({ group: "", index, key: `${d.Name ?? ""} ${baseName(d)}` }));
}

const pick = (list: Entry[], re: RegExp): Entry | null => {
  const hits = list.filter((e) => re.test(e.key));
  return hits.length ? (hits[Math.floor(Math.random() * hits.length)] ?? null) : null;
};
const rand = (a: number, b: number) => a + Math.random() * (b - a);

const RE = {
  smile: /smile|happy|joy|\bexp_01\b/i,
  laugh: /laugh/i,
  angry: /angry/i,
  sad: /sad/i,
  shy: /shy/i,
  surprise: /surprise/i,
  think: /think|trouble|worry|confus/i,
  wave: /wave/i,
  point: /point/i,
  yes: /yes|nod/i,
  talk: /talk/i,
};

/** A Live2D Cubism 4 character, framed on its face and upper body or its whole body. */
export default function Live2DCanvas({ src, coreUrl, mood, level = 0, size = 0, width, height, framing = "bust", reactionTick = 0, onError }: Props) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const moving = useMotion();
  const w = width ?? size;
  const h = height ?? size;
  const live = useRef({ mood, level, moving, onError, reaction: reactionTick });
  live.current = { mood, level, moving, onError, reaction: reactionTick };

  useEffect(() => {
    const view = canvas.current;
    if (!view) return;
    let disposed = false;
    let app: import("pixi.js").Application | null = null;

    void (async () => {
      await loadCore(coreUrl);
      const PIXI = await import("pixi.js");
      const { Live2DModel } = (await import("pixi-live2d-display/cubism4")) as unknown as Live2DModule;
      if (disposed) return;
      Live2DModel.registerTicker(PIXI.Ticker);
      app = new PIXI.Application({
        view,
        width: w,
        height: h,
        backgroundAlpha: 0,
        antialias: true,
        autoDensity: true,
        resolution: Math.min(window.devicePixelRatio || 1, 2),
      });
      const m = await Live2DModel.from(src, { autoInteract: false });
      if (disposed) {
        m.destroy();
        return;
      }

      // Cubism Core 6 moved `renderOrders` from `model.drawables.renderOrders`
      // to `model.renderOrders`, while pixi-live2d-display 0.4 still reads the old path.
      const rawModel = m.internalModel.coreModel._model;
      if (rawModel?.drawables && !rawModel.drawables.renderOrders && rawModel.renderOrders) {
        Object.defineProperty(rawModel.drawables, "renderOrders", {
          configurable: true,
          get: () => rawModel.renderOrders,
        });
      }

      // Frame using visible opaque pixels, ignoring transparent canvas
      // margins and off-center props such as tails.
      const rawW = m.width;
      const rawH = m.height;
      const b = findVisibleBounds(app, PIXI, m) ?? { x0: 0, y0: 0, x1: 1, y1: 1, headX0: 0, headX1: 1 };
      const visW = Math.max(1, rawW * (b.x1 - b.x0));
      const visH = Math.max(1, rawH * (b.y1 - b.y0));
      m.anchor.set(0, 0);
      if (framing === "full") {
        const scale = Math.min((w * 0.94) / visW, (h * 0.94) / visH);
        m.scale.set(scale);
        m.x = w / 2 - rawW * ((b.x0 + b.x1) / 2) * scale;
        m.y = h / 2 - rawH * ((b.y0 + b.y1) / 2) * scale;
      } else {
        const headW = Math.max(1, rawW * (b.headX1 - b.headX0));
        const headCx = (b.headX0 + b.headX1) / 2;
        const ratio = visH / visW;
        const shownH = visH * (ratio > 1.25 ? 0.5 : 0.72);
        const scale = Math.max(h / Math.max(1, shownH), (w * 0.92) / headW);
        m.scale.set(scale);
        m.x = w / 2 - rawW * headCx * scale;
        m.y = -rawH * (b.y0 + (b.y1 - b.y0) * 0.02) * scale;
      }
      app.stage.addChild(m as unknown as import("pixi.js").DisplayObject);

      const im = m.internalModel;
      im.eyeBlink = undefined;
      if (!moving) {
        im.motionManager.stopAllMotions();
        im.motionManager.groups.idle = "__none__";
        im.breath = undefined;
      }

      const motions = motionEntries(im);
      const exprs = expressionEntries(im);
      const playMotion = (e: Entry | null, priority = 2) => {
        if (!e) return false;
        try {
          void m.motion(e.group, e.index, priority).catch(() => {});
          return true;
        } catch {
          return false;
        }
      };
      const setExpr = (e: Entry | null) => {
        try {
          if (e) void m.expression(e.index).catch(() => {});
          else im.motionManager.expressionManager?.resetExpression?.();
        } catch {
          // expressions are optional
        }
      };
      const applyMoodExpr = (md: OrbMood) => {
        if (md === "thinking") setExpr(pick(exprs, RE.think));
        else if (md === "error") setExpr(pick(exprs, RE.sad) ?? pick(exprs, RE.surprise));
        else if (md === "speaking") setExpr(Math.random() < 0.6 ? pick(exprs, RE.smile) : null);
        else setExpr(null);
      };
      const onMood = (md: OrbMood) => {
        applyMoodExpr(md);
        if (md === "thinking") playMotion(pick(motions, RE.think));
        else if (md === "error") playMotion(pick(motions, RE.sad) ?? pick(motions, RE.surprise));
        else if (md === "speaking") playMotion(pick(motions, RE.talk) ?? pick(motions, RE.yes));
      };

      let mouth = 0;
      let blinkAt = performance.now() + 1500 + Math.random() * 2500;
      let t = 0;
      let last = performance.now();
      let prevMood: OrbMood | null = null;
      let seenReaction = live.current.reaction;
      let reactUntil = 0;
      let revertAt = 0;
      let ambientAt = performance.now() + rand(6000, 12000);
      let gazeAt = 0;
      let gx = 0, gy = 0, tgx = 0, tgy = 0;
      im.on("beforeModelUpdate", () => {
        const now = performance.now();
        const dt = Math.min(0.1, (now - last) / 1000);
        last = now;
        const { mood: md, level: lv, moving: mv, reaction } = live.current;
        const core = im.coreModel;

        // Lip sync is always driven by the audio level, last, so motions and expressions never override it.
        const raw = md === "speaking" ? clamp01(typeof lv === "function" ? lv() : lv) : 0;
        mouth += (raw - mouth) * (raw > mouth ? 0.5 : 0.25);
        core.setParameterValueById("ParamMouthOpenY", clamp01(mouth * 1.8));
        if (!mv) return;

        try {
          if (md !== prevMood) {
            prevMood = md;
            onMood(md);
            ambientAt = now + rand(3500, 7000);
            revertAt = 0;
          }
          if (reaction !== seenReaction) {
            seenReaction = reaction;
            const happy = [RE.wave, RE.laugh, RE.surprise, RE.smile, RE.point];
            const re = happy[Math.floor(Math.random() * happy.length)] ?? RE.wave;
            const motion = pick(motions, re) ?? pick(motions, RE.wave) ?? pick(motions, RE.yes);
            const expr = pick(exprs, re) ?? pick(exprs, RE.smile);
            if (expr) setExpr(expr);
            playMotion(motion, 3);
            reactUntil = now + 1400;
            revertAt = now + 3500;
          }
          if (revertAt && now > revertAt) {
            revertAt = 0;
            applyMoodExpr(md);
          }
          if (now > ambientAt) {
            if (md === "idle") {
              if (Math.random() < 0.5) {
                setExpr(pick(exprs, RE.smile));
                revertAt = now + rand(2500, 4000);
              }
              ambientAt = now + rand(8000, 16000);
            } else if (md === "speaking") {
              const r = Math.random();
              playMotion(pick(motions, r < 0.3 ? RE.talk : r < 0.55 ? RE.yes : r < 0.75 ? RE.point : r < 0.9 ? RE.wave : RE.laugh));
              ambientAt = now + rand(3500, 7000);
            } else if (md === "listening") {
              playMotion(pick(motions, RE.yes));
              ambientAt = now + rand(6000, 12000);
            } else ambientAt = now + rand(6000, 12000);
          }
        } catch {
          // expressive extras must never break rendering
        }

        // Natural blink: close and open within about 0.18 s every 2–6 s, sometimes twice.
        const since = now - blinkAt;
        if (since > 0) {
          const k = since / 180;
          const open = k < 0.5 ? 1 - k * 2 : k < 1 ? (k - 0.5) * 2 : 1;
          core.setParameterValueById("ParamEyeLOpen", core.getParameterValueById("ParamEyeLOpen") * open);
          core.setParameterValueById("ParamEyeROpen", core.getParameterValueById("ParamEyeROpen") * open);
          if (k >= 1) blinkAt = now + (Math.random() < 0.18 ? 120 : 2000 + Math.random() * 4000);
        }

        const lively = md === "speaking" ? 1.8 : md === "thinking" ? 1.5 : 1;
        t += dt * lively;
        const amp = md === "speaking" ? 1.6 : md === "thinking" ? 1.3 : 1;
        const react = now < reactUntil ? Math.sin(((reactUntil - now) / 1400) * Math.PI * 3) * ((reactUntil - now) / 1400) : 0;
        const nod = md === "listening" ? Math.sin(t * 1.6) * 3 : 0;

        // Gaze saccades.
        if (now > gazeAt) {
          gazeAt = now + rand(1200, 3800);
          tgx = md === "thinking" ? rand(0.2, 0.7) : rand(-0.5, 0.5);
          tgy = md === "thinking" ? rand(0.4, 0.8) : rand(-0.3, 0.3);
        }
        gx += (tgx - gx) * Math.min(1, dt * 10);
        gy += (tgy - gy) * Math.min(1, dt * 10);

        const add = (id: string, v: number) => core.addParameterValueById(id, v);
        add("ParamAngleX", Math.sin(t * 0.9) * 6 * amp);
        add("ParamAngleY", (md === "thinking" ? 6 : 0) + Math.sin(t * 1.3) * 3 * amp + mouth * 4 + nod + react * 8);
        add("ParamAngleZ", Math.sin(t * 0.7 + 1) * 4 * amp + (md === "listening" ? 5 : 0));
        add("ParamBodyAngleX", Math.sin(t * 0.6 + 0.5) * 3 * amp);
        add("ParamBreath", 0.35 + Math.sin(now / 1100) * 0.3);
        add("ParamEyeBallX", gx);
        add("ParamEyeBallY", gy);
        if (md === "thinking") {
          add("ParamBrowLY", -0.35);
          add("ParamBrowRY", -0.35);
        } else if (md === "speaking") {
          add("ParamBrowLY", Math.sin(t * 2.1) * 0.3 + mouth * 0.3);
          add("ParamBrowRY", Math.sin(t * 2.1 + 0.6) * 0.3 + mouth * 0.3);
          add("ParamCheek", 0.3);
          add("ParamMouthForm", 0.4);
        } else if (md === "error") {
          add("ParamBrowLY", -0.5);
          add("ParamBrowRY", -0.5);
        }
        if (react > 0) {
          add("ParamCheek", react);
          add("ParamMouthForm", react);
        }
      });
    })().catch((err: unknown) => {
      console.error("[Live2D] Failed to load:", src, err);
      if (!disposed) live.current.onError(err);
    });

    return () => {
      disposed = true;
      app?.destroy(false, { children: true, texture: true, baseTexture: true });
    };
  }, [src, coreUrl, w, h, framing, moving]);

  return <canvas ref={canvas} aria-hidden style={{ width: w, height: h }} />;
}
