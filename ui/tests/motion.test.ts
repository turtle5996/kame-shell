import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const css = readFileSync(new URL("../src/styles.css", import.meta.url), "utf8");
const source = readFileSync(new URL("../src/preferences.ts", import.meta.url), "utf8");

test("styles.css only names motion modes that preferences.ts stores", () => {
  const modes = source.match(/export type MotionMode = ([^;]+);/)?.[1].match(/"(\w+)"/g);
  assert.ok(modes, "MotionMode not found");
  const used = [...css.matchAll(/data-motion="(\w+)"/g)].map((m) => `"${m[1]}"`);
  assert.ok(used.length > 0);
  for (const value of used) assert.ok(modes.includes(value), `styles.css uses data-motion=${value}`);
});

test("turning motion off stops animations without the system's help", () => {
  assert.match(css, /^html\[data-motion="off"\] \*,/m);
  assert.match(css, /^html\[data-motion="off"\] \.spinner/m);
});
