import assert from "node:assert/strict";
import { test } from "node:test";
import { keyInput, queueInput, toPagePoint, toUrl, type PageInput } from "../src/browserPage.ts";
import { arrangeSystem } from "../src/components/orbits.ts";
import { clampWidth } from "../src/panelWidth.ts";

test("typed addresses become full URLs", () => {
  assert.equal(toUrl("localhost:5173"), "http://localhost:5173/");
  assert.equal(toUrl(":3000"), "http://localhost:3000/");
  assert.equal(toUrl("192.168.0.2:80/a"), "http://192.168.0.2/a");
  assert.equal(toUrl("naver.com"), "https://naver.com/");
  assert.equal(toUrl("ftp://naver.com"), null);
  assert.equal(toUrl("two words"), null);
});

test("text typed while a request is out goes as one, keys and clicks keep their place", () => {
  const typed: PageInput[] = [
    { text: "a" }, { text: "b" }, { key: "Enter" }, { text: "c" }, { text: "한" },
    { click: { x: 1, y: 2 }, button: "left" }, { text: "d" }, { key: "Backspace" }, { key: "Backspace" },
  ];
  assert.deepEqual(typed.reduce(queueInput, []), [
    { text: "ab" }, { key: "Enter" }, { text: "c한" },
    { click: { x: 1, y: 2 }, button: "left" }, { text: "d" }, { key: "Backspace" }, { key: "Backspace" },
  ]);
  const queue: PageInput[] = [{ text: "x" }];
  queueInput(queue, { text: "y" });
  assert.deepEqual(queue, [{ text: "x" }], "the queue it is given stays as it was");
});

test("keys on the page: named keys by name, characters as text, shortcuts stay here", () => {
  const press = (key: string, mods: Partial<Record<"ctrlKey" | "metaKey" | "altKey", boolean>> = {}) =>
    keyInput({ key, ctrlKey: false, metaKey: false, altKey: false, ...mods });
  for (const key of ["Enter", "Backspace", "Tab", "Escape", "ArrowDown", "Home"]) assert.deepEqual(press(key), { key });
  assert.deepEqual(press("a"), { text: "a" });
  assert.deepEqual(press(" "), { text: " " });
  assert.deepEqual(press("😀"), { text: "😀" });
  assert.equal(press("Shift"), null);
  assert.equal(press("F5"), null);
  assert.equal(press("c", { metaKey: true }), null);
  assert.equal(press("a", { ctrlKey: true }), null);
  assert.equal(press("Enter", { altKey: true }), null);
});

test("a click on a shrunken capture lands on the same spot of the page", () => {
  const box = { left: 100, top: 50, width: 320, height: 200 };
  const size = { width: 1280, height: 800 };
  assert.deepEqual(toPagePoint({ x: 260, y: 150 }, box, size), { x: 640, y: 400 });
  assert.deepEqual(toPagePoint({ x: 100, y: 50 }, box, size), { x: 0, y: 0 });
  assert.deepEqual(toPagePoint({ x: 999, y: 999 }, box, size), { x: 1279, y: 799 });
});

test("the right panel keeps within its limits", () => {
  assert.equal(clampWidth(100, 1400), 260);
  assert.equal(clampWidth(5000, 1000), 700);
  assert.equal(clampWidth(5000, 500), 420);
  assert.equal(clampWidth(360, 1400), 360);
});

test("a hub squeezed by the right panel still has orbits that can be drawn", () => {
  const spec = (id: string) => ({ id, color: "#fff", offline: false });
  const { orbit } = arrangeSystem(spec("sun"), [spec("a"), spec("b")], { width: 14, height: 700 });
  assert.ok(orbit.x > 0 && orbit.y > 0);
});
