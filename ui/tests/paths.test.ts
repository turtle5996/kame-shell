import assert from "node:assert/strict";
import { test } from "node:test";
import { baseName, crumbsOf, joinPath, nameProblem, trimPath } from "../src/paths.ts";

test("joins a new folder to a parent on any server", () => {
  assert.equal(joinPath("/home/kim", "app"), "/home/kim/app");
  assert.equal(joinPath("/", "app"), "/app");
  assert.equal(joinPath("C:\\Users", "app"), "C:\\Users\\app");
  assert.equal(joinPath("C:\\", "app"), "C:\\app");
});

test("ignores separators at the end, but keeps a root", () => {
  assert.equal(trimPath("/home/kim//"), "/home/kim");
  assert.equal(trimPath("/"), "/");
  assert.equal(trimPath("C:\\"), "C:\\");
  assert.equal(baseName("/home/kim/"), "kim");
  assert.equal(baseName("/"), "");
});

test("breadcrumbs lead to every parent", () => {
  assert.deepEqual(
    crumbsOf("/home/kim").map((c) => c.path),
    ["/", "/home", "/home/kim"],
  );
  assert.deepEqual(
    crumbsOf("C:\\Users\\kim").map((c) => c.path),
    ["C:\\", "C:\\Users", "C:\\Users\\kim"],
  );
  assert.deepEqual(crumbsOf("/").map((c) => c.name), ["/"]);
});

test("a name may not leave the parent folder", () => {
  assert.equal(nameProblem("내 앱"), "");
  for (const name of ["..", ".", "a/b", "a\\b"]) assert.notEqual(nameProblem(name), "");
});
