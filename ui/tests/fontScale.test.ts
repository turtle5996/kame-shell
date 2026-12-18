import assert from "node:assert/strict";
import { test } from "node:test";
import {
  applyFontScale,
  changeFontScale,
  clampFontScale,
  fontScaleShortcut,
  rootFontSize,
} from "../src/useFontScale.ts";

test("clamps to whole percentages from 80 to 150", () => {
  assert.equal(clampFontScale(79), 80);
  assert.equal(clampFontScale(-Infinity), 80);
  assert.equal(clampFontScale(110), 110);
  assert.equal(clampFontScale(109.6), 110);
  assert.equal(clampFontScale(151), 150);
});

test("falls back to 100 for stored values that are not numbers", () => {
  for (const value of [undefined, null, "120", NaN, {}]) assert.equal(clampFontScale(value), 100);
});

test("steps by 10 and stops at both ends", () => {
  assert.equal(changeFontScale(100, "up"), 110);
  assert.equal(changeFontScale(100, "down"), 90);
  assert.equal(changeFontScale(150, "up"), 150);
  assert.equal(changeFontScale(80, "down"), 80);
});

test("resets to 100", () => {
  assert.equal(changeFontScale(150, "reset"), 100);
  assert.equal(changeFontScale(80, "reset"), 100);
});

test("scales the root font size, which rem follows", () => {
  assert.equal(parseFloat(rootFontSize(80)).toFixed(2), "12.80");
  assert.equal(rootFontSize(100), "16px");
  assert.equal(parseFloat(rootFontSize(110)).toFixed(2), "17.60");
  assert.equal(rootFontSize(150), "24px");
  assert.equal(rootFontSize(400), "24px");
});

test("applies the size to the root element", (t) => {
  const style = { fontSize: "" };
  Object.assign(globalThis, { document: { documentElement: { style } } });
  t.after(() => Reflect.deleteProperty(globalThis, "document"));
  applyFontScale(125);
  assert.equal(style.fontSize, "20px");
});

test("recognizes the shortcuts with Cmd or Ctrl, but not with Alt", () => {
  const press = (key: string, held = {}) =>
    fontScaleShortcut({ key, metaKey: false, ctrlKey: false, altKey: false, ...held });
  for (const held of [{ metaKey: true }, { ctrlKey: true }]) {
    assert.equal(press("=", held), "up");
    assert.equal(press("+", held), "up");
    assert.equal(press("-", held), "down");
    assert.equal(press("_", held), "down");
    assert.equal(press("0", held), "reset");
    assert.equal(press("1", held), undefined);
    assert.equal(press("=", { ...held, altKey: true }), undefined);
  }
  assert.equal(press("="), undefined);
});
