import assert from "node:assert/strict";
import { test } from "node:test";
import { eventToShortcut, formatShortcut } from "../src/overlayProtocol.ts";

const ev = (init: Partial<KeyboardEvent>) => init as KeyboardEvent;

test("formatShortcut uses Option on a Mac", () => {
  assert.equal(formatShortcut("Alt+.", true), "Option + .");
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

test("shouldClickThrough passes through only outside character, grip, and resize", async () => {
  const { shouldClickThrough } = await import("../src/overlayProtocol.ts");
  const grip = { left: 160, right: 180, top: 260, bottom: 280 };
  const onChar = (x: number, y: number) => x >= 40 && x <= 140 && y >= 20 && y <= 260;

  assert.equal(shouldClickThrough(10, 50, { resizing: false, grip, hit: onChar }), true);
  assert.equal(shouldClickThrough(90, 120, { resizing: false, grip, hit: onChar }), false);
  assert.equal(shouldClickThrough(170, 270, { resizing: false, grip, hit: onChar }), false);
  assert.equal(shouldClickThrough(10, 50, { resizing: true, grip, hit: onChar }), false);
  assert.equal(shouldClickThrough(10, 50, { resizing: false, grip, hit: null }), false);
});
