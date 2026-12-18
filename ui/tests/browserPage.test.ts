import assert from "node:assert/strict";
import { test } from "node:test";
import { isLocalhost, toPagePoint, toUrl } from "../src/browserPage.ts";
import { arrangeSystem } from "../src/components/orbits.ts";
import { clampWidth } from "../src/panelWidth.ts";

test("only this machine is previewed live", () => {
  for (const typed of ["localhost:5173", ":3000", "127.0.0.1:8080/a", "http://[::1]:3000"]) {
    assert.ok(isLocalhost(toUrl(typed)!), typed);
  }
  for (const typed of ["naver.com", "https://google.com", "localhost.evil.com", "192.168.0.2:80"]) {
    assert.ok(!isLocalhost(toUrl(typed)!), typed);
  }
  assert.equal(toUrl("naver.com"), "https://naver.com/");
  assert.equal(isLocalhost(""), false);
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
