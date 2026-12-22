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
