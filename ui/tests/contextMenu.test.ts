import assert from "node:assert/strict";
import { after, test } from "node:test";
import { fileURLToPath } from "node:url";
import { createServer } from "vite";
import type { ContextMenuItem } from "../src/components/ContextMenu.tsx";
import type { Project } from "../src/types.ts";

// Node alone does not read JSX, so Vite loads the components.
const vite = await createServer({
  configFile: false,
  root: fileURLToPath(new URL("..", import.meta.url)),
  logLevel: "error",
  appType: "custom",
  server: { middlewareMode: true, ws: false, watch: null },
  optimizeDeps: { noDiscovery: true },
});
after(() => vite.close());
const { allowsNativeMenu, clampMenuPosition, nextMenuItem } = (await vite.ssrLoadModule(
  "/src/components/ContextMenu.tsx",
)) as typeof import("../src/components/ContextMenu.tsx");
const { groupProjects, pinnedFirst } = (await vite.ssrLoadModule(
  "/src/components/Sidebar.tsx",
)) as typeof import("../src/components/Sidebar.tsx");

test("the menu stays inside the window", () => {
  const menu = { width: 200, height: 240 };
  const viewport = { width: 1000, height: 700 };
  const at = (x: number, y: number) => clampMenuPosition(x, y, menu, viewport);
  assert.deepEqual(at(100, 120), { left: 100, top: 120 });
  assert.deepEqual(at(990, 120), { left: 792, top: 120 });
  assert.deepEqual(at(100, 690), { left: 100, top: 452 });
  assert.deepEqual(at(1000, 700), { left: 792, top: 452 });
  assert.deepEqual(at(0, -5), { left: 8, top: 8 });
  // Larger than the window: the first items are what has to be seen.
  assert.deepEqual(clampMenuPosition(50, 50, menu, { width: 150, height: 100 }), { left: 8, top: 8 });
});

test("the system's menu is left to texts", () => {
  /** An element inside of one that matches this part of the selector. */
  const inside = (part: string) =>
    ({
      closest: (selector: string) => (selector.split(", ").includes(part) ? {} : null),
    }) as unknown as EventTarget;
  for (const part of ["input", "textarea", '[contenteditable="true"]']) {
    assert.equal(allowsNativeMenu(inside(part)), true, part);
  }
  assert.equal(allowsNativeMenu(inside("button")), false);
  assert.equal(allowsNativeMenu(inside("button"), " \n"), false);
  assert.equal(allowsNativeMenu(inside("button"), "selected"), true);
  // The document is a target as well, but no element.
  assert.equal(allowsNativeMenu({} as EventTarget), false);
  assert.equal(allowsNativeMenu(null), false);
});

test("the arrow keys skip what cannot be chosen and go around", () => {
  const item = (disabled = false): ContextMenuItem => ({ label: "x", disabled, onClick: () => undefined });
  const items = [item(true), item(), { type: "separator" as const }, item(), item(true)];
  assert.equal(nextMenuItem(items, -1, 1), 1);
  assert.equal(nextMenuItem(items, 1, 1), 3);
  assert.equal(nextMenuItem(items, 3, 1), 1);
  assert.equal(nextMenuItem(items, -1, -1), 3);
  assert.equal(nextMenuItem(items, 1, -1), 3);
  assert.equal(nextMenuItem([item(true)], -1, 1), -1);
  assert.equal(nextMenuItem([], -1, -1), -1);
});

test("pinned projects come first, and the order stays otherwise", () => {
  const projects = ["a", "b", "c", "d"].map((id) => ({ id }));
  const sorted = (pinned: string[]) => pinnedFirst(projects, pinned).map((p) => p.id).join("");
  assert.equal(sorted([]), "abcd");
  assert.equal(sorted(["d", "b"]), "bdac");
  assert.equal(sorted(["gone", "c"]), "cabd");
  assert.equal(projects.map((p) => p.id).join(""), "abcd");
});

test("copies of one git repository group together whatever their names", () => {
  const project = (id: string, name: string, repo_id?: string): Project =>
    ({ id, node_id: `node-${id}`, name, root_path: `/${name}`, kind: "git", repo_id }) as Project;
  const groups = groupProjects([
    project("a", "kame", "r1"),
    project("b", "kame-server", "r1"),
    project("c", "kame", "r2"),
    project("d", "kame"),
    project("e", "kame"),
  ]);
  assert.deepEqual(
    groups.map((g) => g.members.map((m) => m.id)),
    [["a", "b"], ["c"], ["d"], ["e"]],
  );
});
