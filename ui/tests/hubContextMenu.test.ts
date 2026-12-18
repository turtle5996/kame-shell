import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { after, test } from "node:test";
import { fileURLToPath } from "node:url";
import { createServer } from "vite";
import type { ContextMenuItem } from "../src/components/ContextMenu.tsx";
import type { Node } from "../src/types.ts";

// Once loaded, the preferences apply themselves to the page and the galaxy looks for a canvas.
Object.assign(globalThis, {
  document: {
    documentElement: { dataset: {}, style: {} },
    body: { style: {} },
    createElement: () => ({ getContext: () => null }),
  },
});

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
const { aiMenuItems, hitTest, serverMenuItems, spaceMenuItems } = (await vite.ssrLoadModule(
  "/src/components/Hub.tsx",
)) as typeof import("../src/components/Hub.tsx");
const { clampChatWidth, draggedChatWidth } = (await vite.ssrLoadModule(
  "/src/components/HostChat.tsx",
)) as typeof import("../src/components/HostChat.tsx");

const node = (over: Partial<Node> = {}): Node => ({
  id: "nas",
  name: "home-nas",
  os: "linux",
  is_main_host: false,
  mode: "online",
  accent_color: "#fff",
  ...over,
});

/** Handlers that note their name when called. */
function recorder<K extends string>(...names: K[]) {
  const calls: string[] = [];
  const handlers = Object.fromEntries(names.map((n) => [n, () => void calls.push(n)])) as Record<K, () => void>;
  return { calls, handlers };
}
const labels = (items: ContextMenuItem[]) => items.map((i) => (i.type === "separator" ? "-" : i.label));
const disabled = (items: ContextMenuItem[]) =>
  items.flatMap((i) => (i.type !== "separator" && i.disabled ? [i.label] : []));
const clickAll = (items: ContextMenuItem[]) => {
  for (const item of items) if (item.type !== "separator") item.onClick();
};

const server = () =>
  recorder("onVisit", "onTerminal", "onAddProject", "onPing", "onSetMainHost", "onServers");

test("a server offers its actions, each wired to its own handler", () => {
  const { calls, handlers } = server();
  const items = serverMenuItems({ node: node(), online: true, ...handlers });
  assert.deepEqual(labels(items), [
    "서버 열기 (AI 보기)",
    "터미널 열기",
    "새 프로젝트 추가",
    "연결 테스트 · 동기화",
    "메인 호스트로 지정",
    "-",
    "서버 설정 열기",
  ]);
  assert.deepEqual(disabled(items), []);
  clickAll(items);
  assert.deepEqual(calls, ["onVisit", "onTerminal", "onAddProject", "onPing", "onSetMainHost", "onServers"]);
});

test("the Main Host cannot be made the Main Host", () => {
  const items = serverMenuItems({ node: node({ is_main_host: true }), online: true, ...server().handlers });
  assert.equal(labels(items).includes("메인 호스트로 지정"), false);
});

test("an offline server can be tested, but not used", () => {
  const { handlers } = server();
  assert.deepEqual(disabled(serverMenuItems({ node: node({ mode: "offline" }), online: true, ...handlers })), [
    "터미널 열기",
    "메인 호스트로 지정",
  ]);
  assert.deepEqual(disabled(serverMenuItems({ node: node(), online: false, ...handlers })), [
    "터미널 열기",
    "연결 테스트 · 동기화",
    "메인 호스트로 지정",
  ]);
});

test("only a planet can become the sun", () => {
  const { calls, handlers } = recorder("onChat", "onPromote", "onPersona");
  const planet = aiMenuItems({ primary: false, reachable: true, online: true, ...handlers });
  assert.deepEqual(labels(planet), ["대화 열기", "태양 AI로 지정", "역할 · 메모리 편집"]);
  clickAll(planet);
  assert.deepEqual(calls, ["onChat", "onPromote", "onPersona"]);
  const sun = aiMenuItems({ primary: true, reachable: false, online: true, ...handlers });
  assert.deepEqual(labels(sun), ["대화 열기", "역할 · 메모리 편집"]);
  assert.deepEqual(disabled(sun), ["대화 열기"]);
});

test("empty space offers what concerns all servers", () => {
  const { calls, handlers } = recorder("onServers", "onMeshSync", "onAddProject");
  const items = spaceMenuItems({ online: true, ...handlers });
  assert.deepEqual(labels(items), ["서버 추가 · 페어링", "전체 서버 상호 동기화", "새 프로젝트 추가"]);
  clickAll(items);
  assert.deepEqual(calls, ["onServers", "onMeshSync", "onAddProject"]);
  assert.deepEqual(disabled(spaceMenuItems({ online: false, ...handlers })), ["전체 서버 상호 동기화"]);
});

test("a hit is a server, an AI, a control or empty space", () => {
  /** An element inside of one that matches this part of the selector. */
  const inside = (part: string, dataset: Record<string, string> = {}) =>
    ({
      closest: (selector: string) => (selector.split(", ").includes(part) ? { dataset } : null),
    }) as unknown as EventTarget;
  assert.deepEqual(hitTest(inside(".orb", { server: "nas" })), { kind: "server", id: "nas" });
  assert.deepEqual(hitTest(inside(".orb", { ai: "nas:claude" })), { kind: "ai", id: "nas:claude" });
  // A server without an AI still has a sun.
  assert.deepEqual(hitTest(inside(".orb")), { kind: "control" });
  for (const part of ["button", ".hub-tool", ".hub-note"]) {
    assert.deepEqual(hitTest(inside(part)), { kind: "control" }, part);
  }
  assert.equal(hitTest(inside("canvas")), null);
  assert.equal(hitTest(null), null);
});

test("either edge of the chat widens it on both sides, within its limits", () => {
  assert.equal(draggedChatWidth(680, 50, 1, 1600), 780);
  assert.equal(draggedChatWidth(680, -50, -1, 1600), 780);
  assert.equal(draggedChatWidth(680, 50, -1, 1600), 580);
  assert.equal(draggedChatWidth(680, -500, 1, 1600), 440);
  assert.equal(draggedChatWidth(680, 900, 1, 1600), 1280);
  assert.equal(draggedChatWidth(680, 900, 1, 1000), 968);
  assert.equal(clampChatWidth(680, 300), 440);
});

test("a menu never shows the focus ring", () => {
  const read = (path: string) => readFileSync(new URL(`../src/${path}`, import.meta.url), "utf8");
  // Outside of any layer, the global ring beats the utility classes, so it takes this rule.
  assert.match(
    read("styles.css"),
    /\[role="menu"\]:focus,\s*\[role="menu"\]:focus-visible \{\s*outline: none;/,
  );
  for (const file of ["components/ContextMenu.tsx", "components/FilePanel.tsx"]) {
    assert.match(read(file), /focus:outline-none focus-visible:outline-none/, file);
  }
});
