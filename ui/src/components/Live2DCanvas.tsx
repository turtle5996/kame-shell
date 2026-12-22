import { useEffect, useRef } from "react";
import { useMotion } from "../preferences";
import type { OrbMood } from "./OrbCanvas";

interface Props {
  /** URL of the .model3.json. */
  src: string;
  coreUrl: string;
  mood: OrbMood;
  level?: number | (() => number);
  size: number;
  onError: (err: unknown) => void;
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
  motionManager: { groups: { idle?: string }; stopAllMotions(): void };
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

/** A Live2D Cubism 4 character, framed on its face and upper body. */
export default function Live2DCanvas({ src, coreUrl, mood, level = 0, size, onError }: Props) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const moving = useMotion();
  const live = useRef({ mood, level, moving, onError });
  live.current = { mood, level, moving, onError };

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
        width: size,
        height: size,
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

      // Frame the face and shoulders using visible opaque pixels, ignoring
      // transparent canvas margins and off-center props such as tails.
      const rawW = m.width;
      const rawH = m.height;
      const b = findVisibleBounds(app, PIXI, m) ?? { x0: 0, y0: 0, x1: 1, y1: 1, headX0: 0, headX1: 1 };
      const visW = rawW * (b.x1 - b.x0);
      const visH = rawH * (b.y1 - b.y0);
      const headW = Math.max(1, rawW * (b.headX1 - b.headX0));
      const headCx = (b.headX0 + b.headX1) / 2;
      const ratio = visH / Math.max(1, visW);
      const shownH = visH * (ratio > 1.25 ? 0.5 : 0.72);
      const scale = Math.max(size / Math.max(1, shownH), (size * 0.92) / headW);
      m.anchor.set(0, 0);
      m.scale.set(scale);
      m.x = size / 2 - rawW * headCx * scale;
      m.y = -rawH * (b.y0 + (b.y1 - b.y0) * 0.02) * scale;
      app.stage.addChild(m as unknown as import("pixi.js").DisplayObject);

      const im = m.internalModel;
      im.eyeBlink = undefined;
      if (!moving) {
        im.motionManager.stopAllMotions();
        im.motionManager.groups.idle = "__none__";
        im.breath = undefined;
      }

      let mouth = 0;
      let blinkAt = performance.now() + 1500 + Math.random() * 2500;
      let t = 0;
      let last = performance.now();
      im.on("beforeModelUpdate", () => {
        const now = performance.now();
        const dt = Math.min(0.1, (now - last) / 1000);
        last = now;
        const { mood: md, level: lv, moving: mv } = live.current;
        const core = im.coreModel;

        const raw = md === "speaking" ? clamp01(typeof lv === "function" ? lv() : lv) : 0;
        mouth += (raw - mouth) * (raw > mouth ? 0.5 : 0.25);
        core.setParameterValueById("ParamMouthOpenY", clamp01(mouth * 1.8));
        if (!mv) return;

        // Natural blink: close and open within about 0.18 s every 2–6 s.
        const since = now - blinkAt;
        if (since > 0) {
          const k = since / 180;
          const open = k < 0.5 ? 1 - k * 2 : k < 1 ? (k - 0.5) * 2 : 1;
          core.setParameterValueById("ParamEyeLOpen", core.getParameterValueById("ParamEyeLOpen") * open);
          core.setParameterValueById("ParamEyeROpen", core.getParameterValueById("ParamEyeROpen") * open);
          if (k >= 1) blinkAt = now + 2000 + Math.random() * 4000;
        }

        const lively = md === "speaking" ? 1.8 : md === "thinking" ? 1.5 : 1;
        t += dt * lively;
        const amp = md === "speaking" ? 1.6 : md === "thinking" ? 1.3 : 1;
        core.addParameterValueById("ParamAngleX", Math.sin(t * 0.9) * 6 * amp);
        core.addParameterValueById("ParamAngleY", (md === "thinking" ? 6 : 0) + Math.sin(t * 1.3) * 3 * amp + mouth * 4);
        core.addParameterValueById("ParamAngleZ", Math.sin(t * 0.7 + 1) * 4 * amp);
        core.addParameterValueById("ParamBodyAngleX", Math.sin(t * 0.6 + 0.5) * 3 * amp);
      });
    })().catch((err: unknown) => {
      console.error("[Live2D] Failed to load:", src, err);
      if (!disposed) live.current.onError(err);
    });

    return () => {
      disposed = true;
      app?.destroy(false, { children: true, texture: true, baseTexture: true });
    };
  }, [src, coreUrl, size, moving]);

  return <canvas ref={canvas} aria-hidden className="size-full" style={{ width: size, height: size }} />;
}
