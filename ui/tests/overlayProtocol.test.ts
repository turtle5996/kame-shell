import assert from "node:assert/strict";
import { test } from "node:test";
import {
  DEFAULT_LIVE_CALL_SHORTCUT,
  DEFAULT_MIC_SHORTCUT,
  DEFAULT_OVERLAY_SHORTCUT,
  eventToShortcut,
  formatShortcut,
} from "../src/overlayProtocol.ts";

const ev = (init: Partial<KeyboardEvent>) => init as KeyboardEvent;

test("formatShortcut uses Option on a Mac", () => {
  assert.equal(formatShortcut(DEFAULT_OVERLAY_SHORTCUT, true), "Option + .");
  assert.equal(formatShortcut(DEFAULT_MIC_SHORTCUT, true), "Option + M");
  assert.equal(formatShortcut(DEFAULT_LIVE_CALL_SHORTCUT, true), "Option + L");
  assert.equal(
    formatShortcut("Ctrl+Shift+Space", true),
    "Ctrl + Shift + Space",
  );
  assert.equal(formatShortcut("Meta+K", true), "Cmd + K");
});
test("formatShortcut keeps Alt elsewhere", () => {
  assert.equal(formatShortcut("Alt+.", false), "Alt + .");
  assert.equal(formatShortcut("Meta+K", false), "Win + K");
});

test("eventToShortcut converts modifier plus key", () => {
  assert.equal(
    eventToShortcut(ev({ key: "≥", code: "Period", altKey: true })),
    "Alt+.",
  );
  assert.equal(
    eventToShortcut(
      ev({ key: " ", code: "Space", ctrlKey: true, shiftKey: true }),
    ),
    "Ctrl+Shift+Space",
  );
  assert.equal(
    eventToShortcut(ev({ key: "k", code: "KeyK", metaKey: true })),
    "Meta+K",
  );
  assert.equal(
    eventToShortcut(ev({ key: "F5", code: "F5", altKey: true })),
    "Alt+F5",
  );
});
test("eventToShortcut ignores modifier-only presses", () => {
  assert.equal(
    eventToShortcut(ev({ key: "Alt", code: "AltLeft", altKey: true })),
    null,
  );
  assert.equal(
    eventToShortcut(ev({ key: "Shift", code: "ShiftLeft", shiftKey: true })),
    null,
  );
});

test("isAvatarUrl accepts data and app character URLs", async () => {
  const { isAvatarUrl } = await import("../src/overlayProtocol.ts");
  assert.equal(isAvatarUrl("data:image/png;base64,AA"), true);
  assert.equal(isAvatarUrl("kamechar://localhost/models/a/b.png", "image"), true);
  assert.equal(isAvatarUrl("http://kamechar.localhost/models/a/m.model3.json", "live2d"), true);
  assert.equal(isAvatarUrl("kamechar://localhost/models/a/b.png", "live2d"), false);
  assert.equal(isAvatarUrl("data:image/png;base64,AA", "live2d"), false);
  assert.equal(isAvatarUrl("https://example.com/a.png"), false);
  assert.equal(isAvatarUrl(42), false);
});

test("stripCommonFolder removes the picked folder's name", async () => {
  const { stripCommonFolder } = await import("../src/characterStore.ts");
  assert.deepEqual(stripCommonFolder(["Hiyori/Hiyori.model3.json", "Hiyori/tex/a.png"]), ["Hiyori.model3.json", "tex/a.png"]);
  assert.deepEqual(stripCommonFolder(["a.model3.json", "tex/a.png"]), ["a.model3.json", "tex/a.png"]);
});

test("shouldClickThrough passes through only outside character, grips, and resize", async () => {
  const { shouldClickThrough } = await import("../src/overlayProtocol.ts");
  const topGrip = { left: 0, right: 20, top: 0, bottom: 20 };
  const bottomGrip = { left: 160, right: 180, top: 260, bottom: 280 };
  const grips = [topGrip, bottomGrip];
  const onChar = (x: number, y: number) => x >= 40 && x <= 140 && y >= 20 && y <= 260;

  assert.equal(shouldClickThrough(10, 50, { resizing: false, grips, hit: onChar }), true);
  assert.equal(shouldClickThrough(90, 120, { resizing: false, grips, hit: onChar }), false);
  assert.equal(shouldClickThrough(10, 10, { resizing: false, grips, hit: onChar }), false);
  assert.equal(shouldClickThrough(170, 270, { resizing: false, grips, hit: onChar }), false);
  assert.equal(shouldClickThrough(10, 50, { resizing: true, grips, hit: onChar }), false);
  assert.equal(shouldClickThrough(10, 50, { resizing: false, grips, hit: null }), false);
});

test("inCircle and inPill match circular cores and rounded pills", async () => {
  const { inCircle, inPill } = await import("../src/overlayProtocol.ts");
  const core = { left: 50, right: 150, top: 10, bottom: 110 }; // 100x100 centered at (100, 60)
  assert.equal(inCircle(100, 60, core, 0, 0.94), true);
  assert.equal(inCircle(146, 60, core, 0, 0.94), true);
  assert.equal(inCircle(52, 12, core, 4, 0.94), false); // transparent corner outside circle

  const pill = { left: 0, right: 148, top: 0, bottom: 64 }; // capsule radius 32
  assert.equal(inPill(74, 32, pill), true);
  assert.equal(inPill(16, 32, pill), true);
  assert.equal(inPill(2, 2, pill), false); // transparent corner outside rounded-full
});

test("scaleFromDrag handles both top-left and bottom-right grips", async () => {
  const { scaleFromDrag } = await import("../src/overlayProtocol.ts");
  const base = [150, 200] as const;

  // Bottom-right: drag out (+dx/+dy) grows, drag in (-dx/-dy) shrinks.
  assert.equal(scaleFromDrag("bottom-right", 2, 75, 0, base, 0.5, 10), 2.5);
  assert.equal(scaleFromDrag("bottom-right", 2, 0, -100, base, 0.5, 10), 1.5);

  // Top-left: drag in (+dx/+dy) shrinks, drag out (-dx/-dy) grows.
  assert.equal(scaleFromDrag("top-left", 5, 0, 200, base, 0.5, 10), 4);
  assert.equal(scaleFromDrag("top-left", 5, 150, 200, base, 0.5, 10), 4);
  assert.equal(scaleFromDrag("top-left", 5, -75, -50, base, 0.5, 10), 5.5);

  // Clamping at min/max bounds.
  assert.equal(scaleFromDrag("top-left", 1, 500, 500, base, 0.5, 10), 0.5);
  assert.equal(scaleFromDrag("top-left", 9.5, -500, -500, base, 0.5, 10), 10);
});

test("cooldown lets one call through per period", async () => {
  const { cooldown } = await import("../src/overlayProtocol.ts");
  let now = 0;
  const may = cooldown(6000, () => now);
  assert.equal(may(), true);
  now = 5999;
  assert.equal(may(), false);
  now = 6000;
  assert.equal(may(), true);
});
