import { useEffect, useRef } from "react";
import { matchLive2DExpression, type ExpressionEntry } from "../characterStore";
import { useMotion } from "../preferences";
import { type AvatarSnapshot, SNAPSHOT_PX, toJpeg } from "../avatarSnapshot";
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
  /** Expression requested by the live call AI. */
  expression?: { name: string; seq: number } | null;
  /** True while the user is dragging the overlay window. */
  dragging?: boolean;
  onError: (err: unknown) => void;
  /** Gets a test of whether a point of the window is on the character. */
  hitRef?: HitRef;
}

export type HitRef = { current: ((clientX: number, clientY: number) => boolean) | null };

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

const WHOLE: VisibleBounds = { x0: 0, y0: 0, x1: 1, y1: 1, headX0: 0, headX1: 1 };

/**
 * Cubism Core 6 moved `renderOrders` from `model.drawables.renderOrders` to
 * `model.renderOrders`, while pixi-live2d-display 0.4 still reads the old path.
 */
function fixRenderOrders(m: Model) {
  const rawModel = m.internalModel.coreModel._model;
  if (rawModel?.drawables && !rawModel.drawables.renderOrders && rawModel.renderOrders) {
    Object.defineProperty(rawModel.drawables, "renderOrders", {
      configurable: true,
      get: () => rawModel.renderOrders,
    });
  }
}

/** Fits the whole body; `rawW` and `rawH` are the size of the model at scale 1. */
function frameFull(m: Model, b: VisibleBounds, rawW: number, rawH: number, w: number, h: number) {
  const visW = Math.max(1, rawW * (b.x1 - b.x0));
  const visH = Math.max(1, rawH * (b.y1 - b.y0));
  const scale = Math.min((w * 0.94) / visW, (h * 0.94) / visH);
  m.anchor.set(0, 0);
  m.scale.set(scale);
  m.x = w / 2 - rawW * ((b.x0 + b.x1) / 2) * scale;
  m.y = h / 2 - rawH * ((b.y0 + b.y1) / 2) * scale;
}

/** Draws the whole character once, off the screen. */
export async function captureLive2DSnapshot(src: string, coreUrl: string): Promise<AvatarSnapshot> {
  await loadCore(coreUrl);
  const PIXI = await import("pixi.js");
  const { Live2DModel } = (await import("pixi-live2d-display/cubism4")) as unknown as Live2DModule;
  Live2DModel.registerTicker(PIXI.Ticker);
  const app = new PIXI.Application({
    width: SNAPSHOT_PX,
    height: SNAPSHOT_PX,
    backgroundAlpha: 0,
    antialias: true,
    autoStart: false,
    preserveDrawingBuffer: true,
  });
  try {
    const m = await Live2DModel.from(src, { autoInteract: false });
    fixRenderOrders(m);
    const [rawW, rawH] = [m.width, m.height];
    frameFull(m, findVisibleBounds(app, PIXI, m) ?? WHOLE, rawW, rawH, SNAPSHOT_PX, SNAPSHOT_PX);
    app.stage.addChild(m as unknown as import("pixi.js").DisplayObject);
    app.render();
    return toJpeg(app.view, SNAPSHOT_PX, SNAPSHOT_PX);
  } finally {
    app.destroy(true, { children: true, texture: true, baseTexture: true });
  }
}

/** How far outside the drawn pixels a click still counts, in CSS pixels. */
const HIT_SLOP = 4;

/** Keeps the opaque pixels of the framed model; its idle motion is small enough for one look. */
function makeHitTest(app: import("pixi.js").Application, PIXI: typeof import("pixi.js"), m: Model, view: HTMLCanvasElement, w: number, h: number): HitRef["current"] {
  try {
    const extract = (app.renderer as unknown as { extract?: { pixels(target: unknown): Uint8Array } }).extract;
    if (!extract) return null;
    const rt = PIXI.RenderTexture.create({ width: w, height: h, resolution: 1 });
    app.renderer.render(m as unknown as import("pixi.js").DisplayObject, { renderTexture: rt, clear: true });
    const pixels = extract.pixels(rt);
    rt.destroy(true);
    let anyOpaque = false;
    for (let i = 3; i < pixels.length; i += 4) {
      if ((pixels[i] ?? 0) > 20) {
        anyOpaque = true;
        break;
      }
    }
    if (!anyOpaque) return null;
    const opaque = (x: number, y: number) => x >= 0 && y >= 0 && x < w && y < h && (pixels[(y * w + x) * 4 + 3] ?? 0) > 20;
    return (clientX, clientY) => {
      const rect = view.getBoundingClientRect();
      const x = Math.round(clientX - rect.left);
      const y = Math.round(clientY - rect.top);
      return [-HIT_SLOP, 0, HIT_SLOP].some((dx) => [-HIT_SLOP, 0, HIT_SLOP].some((dy) => opaque(x + dx, y + dy)));
    };
  } catch (err) {
    console.warn("[Live2D] Failed to make the hit test:", err);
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

function expressionEntries(im: InternalModel): ExpressionEntry[] {
  const defs = im.motionManager.expressionManager?.definitions ?? im.settings?.expressions ?? [];
  return defs.map((d, index) => {
    const fileBase = baseName(d);
    const name = (d.Name ?? "").trim() || fileBase;
    return { group: "", index, name, fileBase, key: `${d.Name ?? ""} ${fileBase}` };
  });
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
  surprise: /surprise|shock|startle|odoroki|bikkuri|놀람|놀라|깜짝|驚/i,
  think: /think|trouble|worry|confus/i,
  wave: /wave/i,
  point: /point/i,
  yes: /yes|nod/i,
  talk: /talk/i,
};

/** A Live2D Cubism 4 character, framed on its face and upper body or its whole body. */
export default function Live2DCanvas({ src, coreUrl, mood, level = 0, size = 0, width, height, framing = "bust", reactionTick = 0, expression = null, dragging = false, onError, hitRef }: Props) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const moving = useMotion();
  const w = width ?? size;
  const h = height ?? size;
  const live = useRef({ mood, level, moving, onError, reaction: reactionTick, expression, dragging });
  live.current = { mood, level, moving, onError, reaction: reactionTick, expression, dragging };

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
        resolution: Math.min(window.devicePixelRatio || 1, 2, 4096 / Math.max(w, h, 1)),
      });
      const m = await Live2DModel.from(src, { autoInteract: false });
      if (disposed) {
        m.destroy();
        return;
      }

      fixRenderOrders(m);

      // Frame using visible opaque pixels, ignoring transparent canvas
      // margins and off-center props such as tails.
      const rawW = m.width;
      const rawH = m.height;
      const b = findVisibleBounds(app, PIXI, m) ?? WHOLE;
      const visW = Math.max(1, rawW * (b.x1 - b.x0));
      const visH = Math.max(1, rawH * (b.y1 - b.y0));
      m.anchor.set(0, 0);
      if (framing === "full") {
        frameFull(m, b, rawW, rawH, w, h);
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
      if (hitRef) hitRef.current = makeHitTest(app, PIXI, m, view, w, h);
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
        if (md === "error") setExpr(pick(exprs, RE.sad) ?? pick(exprs, RE.surprise));
        else setExpr(null);
      };
      const exprMap: Record<string, RegExp | null> = {
        neutral: null,
        happy: RE.smile,
        smile: RE.smile,
        angry: RE.angry,
        sad: RE.sad,
        surprised: RE.surprise,
        surprise: RE.surprise,
        shy: RE.shy,
        thinking: RE.think,
        laugh: RE.laugh,
        wave: RE.wave,
      };
      const applyEmotion = (name: string): boolean => {
        const lower = name.trim().toLowerCase();
        if (!lower || lower === "neutral") {
          setExpr(null);
          return false;
        }
        const re = exprMap[lower] ?? null;
        const expr = matchLive2DExpression(exprs, name, re);
        if (expr) setExpr(expr);
        if (re) playMotion(pick(motions, re), 3);
        return !!expr;
      };

      let mouth = 0;
      let nod = 0;
      let smoothAmp = 0.55;
      let smoothLively = 0.85;
      let smoothTiltZ = 0;
      let smoothLiftY = 0;
      let smoothDrag = 0;
      let blinkAt = performance.now() + 2200 + Math.random() * 2800;
      let t = 0;
      let last = performance.now();
      let prevMood: OrbMood | null = null;
      let prevDragging = false;
      let dragExprHasFile = false;
      let seenReaction = live.current.reaction;
      let seenExprSeq = live.current.expression?.seq ?? 0;
      let activeEmotion = "";
      let activeEmotionRaw = "";
      let activeEmotionHasFile = false;
      let emotionUntil = 0;
      let reactUntil = 0;
      let gazeAt = 0;
      let gx = 0, gy = 0, tgx = 0, tgy = 0;
      im.on("beforeModelUpdate", () => {
        const now = performance.now();
        const dt = Math.min(0.1, (now - last) / 1000);
        last = now;
        const { mood: md, level: lv, moving: mv, reaction, expression: extExpr, dragging: isDragging } = live.current;
        const core = im.coreModel;

        // Lip sync is always driven by the audio level, last, so motions and expressions never override it.
        const raw = md === "speaking" ? clamp01(typeof lv === "function" ? lv() : lv) : 0;
        mouth += (raw - mouth) * (raw > mouth ? 0.5 : 0.25);
        const dragMouth = isDragging && md !== "speaking" && !dragExprHasFile ? 0.28 : 0;
        core.setParameterValueById("ParamMouthOpenY", clamp01(Math.max(mouth * 1.8, dragMouth)));
        if (!mv) return;

        try {
          if (isDragging !== prevDragging) {
            prevDragging = isDragging;
            if (isDragging) {
              dragExprHasFile = applyEmotion("surprised");
            } else if (activeEmotion && (!emotionUntil || now <= emotionUntil)) {
              activeEmotionHasFile = applyEmotion(activeEmotionRaw || activeEmotion);
            } else {
              applyMoodExpr(md);
            }
          }
          if (extExpr && extExpr.seq !== seenExprSeq) {
            seenExprSeq = extExpr.seq;
            const rawName = extExpr.name.trim();
            const lower = rawName.toLowerCase();
            if (!lower || lower === "neutral") {
              activeEmotion = "";
              activeEmotionRaw = "";
              activeEmotionHasFile = false;
              emotionUntil = 0;
              if (!isDragging) applyMoodExpr(md);
            } else {
              activeEmotion = lower;
              activeEmotionRaw = rawName;
              activeEmotionHasFile = isDragging ? false : applyEmotion(rawName);
              emotionUntil = now + 7000;
            }
          }
          if (md !== prevMood) {
            prevMood = md;
            if (!isDragging && !activeEmotion) applyMoodExpr(md);
          }
          if (reaction !== seenReaction) {
            seenReaction = reaction;
            const picks = ["wave", "happy", "surprised"] as const;
            const name = picks[Math.floor(Math.random() * picks.length)] ?? "happy";
            activeEmotion = name;
            activeEmotionRaw = name;
            activeEmotionHasFile = isDragging ? false : applyEmotion(name);
            reactUntil = now + 1000;
            emotionUntil = now + 3000;
          }
          if (emotionUntil && now > emotionUntil) {
            emotionUntil = 0;
            activeEmotion = "";
            activeEmotionRaw = "";
            activeEmotionHasFile = false;
            if (!isDragging) applyMoodExpr(md);
          }
        } catch {
          // expressive extras must never break rendering
        }

        // Natural blink: close and open within about 0.18 s every 2.5–6 s, occasionally twice.
        const since = now - blinkAt;
        if (since > 0) {
          const k = since / 180;
          const open = k < 0.5 ? 1 - k * 2 : k < 1 ? (k - 0.5) * 2 : 1;
          core.setParameterValueById("ParamEyeLOpen", core.getParameterValueById("ParamEyeLOpen") * open);
          core.setParameterValueById("ParamEyeROpen", core.getParameterValueById("ParamEyeROpen") * open);
          if (k >= 1) blinkAt = now + (Math.random() < 0.12 ? 130 : 2500 + Math.random() * 3500);
        }

        const blend = Math.min(1, dt * 4.5);
        smoothLively += ((md === "speaking" ? 1.15 : 0.85) - smoothLively) * blend;
        t += dt * smoothLively;
        smoothAmp += ((md === "speaking" ? 0.8 : 0.55) - smoothAmp) * blend;
        smoothTiltZ += ((md === "listening" ? 2.5 : 0) - smoothTiltZ) * blend;
        smoothLiftY += ((md === "thinking" ? 3 : 0) - smoothLiftY) * blend;
        smoothDrag += ((isDragging ? 1 : 0) - smoothDrag) * Math.min(1, dt * 10);
        const targetNod = md === "speaking" ? Math.min(1, mouth * 1.4) : 0;
        nod += (targetNod - nod) * Math.min(1, dt * 3.5);
        const react = now < reactUntil ? Math.sin(((reactUntil - now) / 1000) * Math.PI * 2) * ((reactUntil - now) / 1000) : 0;

        // Calm gaze shifts.
        if (now > gazeAt) {
          gazeAt = now + rand(2500, 6000);
          tgx = md === "thinking" ? rand(0.15, 0.4) : rand(-0.25, 0.25);
          tgy = md === "thinking" ? rand(0.2, 0.45) : rand(-0.12, 0.12);
        }
        gx += (tgx - gx) * Math.min(1, dt * 6);
        gy += (tgy - gy) * Math.min(1, dt * 6);

        const dragSway = smoothDrag > 0.01 ? Math.sin(now / 110) * 3.5 * smoothDrag : 0;
        const add = (id: string, v: number) => core.addParameterValueById(id, v);
        add("ParamAngleX", Math.sin(t * 0.7) * 2.6 * smoothAmp);
        add("ParamAngleY", smoothLiftY + Math.sin(t * 1.0) * 1.6 * smoothAmp + nod * 1.6 + react * 4 + smoothDrag * 2);
        add("ParamAngleZ", Math.sin(t * 0.5 + 1) * 1.8 * smoothAmp + smoothTiltZ + dragSway);
        add("ParamBodyAngleX", Math.sin(t * 0.45 + 0.5) * 1.4 * smoothAmp + dragSway * 0.6);
        add("ParamBreath", 0.35 + Math.sin(now / 1200) * 0.28);
        add("ParamEyeBallX", gx);
        add("ParamEyeBallY", gy);

        // Subtle procedural fallback only when an explicit emotion has no matching .exp3.json file.
        if (isDragging && !dragExprHasFile) {
          add("ParamBrowLY", 0.75);
          add("ParamBrowRY", 0.75);
        } else if (!isDragging && activeEmotion && !activeEmotionHasFile) {
          if (activeEmotion === "angry") {
            add("ParamBrowLY", -0.8);
            add("ParamBrowRY", -0.8);
            add("ParamMouthForm", -0.7);
          } else if (activeEmotion === "sad") {
            add("ParamBrowLY", -0.5);
            add("ParamBrowRY", -0.5);
            add("ParamMouthForm", -0.6);
            add("ParamAngleY", -4);
          } else if (activeEmotion === "happy" || activeEmotion === "smile" || activeEmotion === "laugh") {
            add("ParamCheek", 0.45);
            add("ParamMouthForm", 0.7);
          } else if (activeEmotion === "surprised" || activeEmotion === "surprise") {
            add("ParamBrowLY", 0.7);
            add("ParamBrowRY", 0.7);
          } else if (activeEmotion === "shy") {
            add("ParamCheek", 0.8);
            add("ParamAngleZ", -5);
          } else if (activeEmotion === "thinking") {
            add("ParamBrowLY", -0.25);
            add("ParamBrowRY", 0.15);
          }
        }
        if (md === "error" && !activeEmotion) {
          add("ParamBrowLY", -0.4);
          add("ParamBrowRY", -0.4);
        }
      });
    })().catch((err: unknown) => {
      console.error("[Live2D] Failed to load:", src, err);
      if (!disposed) live.current.onError(err);
    });

    return () => {
      disposed = true;
      if (hitRef) hitRef.current = null;
      app?.destroy(false, { children: true, texture: true, baseTexture: true });
    };
  }, [src, coreUrl, w, h, framing, moving, hitRef]);

  return <canvas ref={canvas} aria-hidden style={{ width: w, height: h }} />;
}
