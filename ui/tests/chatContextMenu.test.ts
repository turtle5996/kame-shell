import assert from "node:assert/strict";
import { after, test } from "node:test";
import { fileURLToPath } from "node:url";
import { createServer } from "vite";
import type { ContextMenuItem } from "../src/components/ContextMenu.tsx";
import { closeTab, type OpenTab, type ProjectTabs } from "../src/openTabs.ts";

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
// The preferences are applied to the page as soon as they are loaded.
const element = () => ({ dataset: {}, style: { setProperty: () => {} } });
Object.assign(globalThis, { document: { documentElement: element(), body: element() } });
const { chatMenuItems, linkMenuItems, refillDraft, refillText } = (await vite.ssrLoadModule(
  "/src/components/Chat.tsx",
)) as typeof import("../src/components/Chat.tsx");
const { tabMenuItems } = (await vite.ssrLoadModule(
  "/src/components/TabBar.tsx",
)) as typeof import("../src/components/TabBar.tsx");

const labels = (items: ContextMenuItem[]) => items.map((item) => (item.type === "separator" ? "-" : item.label));
const find = (items: ContextMenuItem[], label: string) => {
  const item = items.find((i) => i.type !== "separator" && i.label === label);
  assert.ok(item && item.type !== "separator", label);
  return item;
};

/** Everything the chat menu can do, writing down what was done. */
function actions() {
  const done: string[] = [];
  const log = (name: string) => (text?: string) => void done.push(text === undefined ? name : `${name}:${text}`);
  return {
    done,
    all: {
      copy: log("copy"),
      refill: log("refill"),
      speak: log("speak"),
      reset: () => log("reset")(),
      compact: () => log("compact")(),
      persona: () => log("persona")(),
    },
  };
}

test("the menu of a user's message copies it or writes it again", () => {
  const { done, all } = actions();
  const message = { role: "user" as const, content: "안녕" };
  const items = chatMenuItems(message, "", all);
  assert.deepEqual(labels(items), ["메시지 복사", "입력창에 다시 넣기", "-", "대화 압축 (/compact)", "새 대화 시작"]);
  find(items, "메시지 복사").onClick();
  find(items, "입력창에 다시 넣기").onClick();
  assert.deepEqual(done, ["copy:안녕", "refill:안녕"]);
});

test("the menu of a link opens it in the app or outside", () => {
  const done: string[] = [];
  const open = {
    openInApp: (url: string) => void done.push(`app:${url}`),
    openExternal: (url: string) => void done.push(`external:${url}`),
  };
  const items = linkMenuItems("https://a.dev/", open);
  assert.deepEqual(labels(items), ["kame-shell 브라우저에서 열기", "기본 브라우저에서 열기"]);
  find(items, "kame-shell 브라우저에서 열기").onClick();
  find(items, "기본 브라우저에서 열기").onClick();
  assert.deepEqual(done, ["app:https://a.dev/", "external:https://a.dev/"]);
  assert.deepEqual(labels(linkMenuItems("mailto:a@a.dev", open)), ["메일 앱에서 열기"]);
});

test("the menu of a reply copies it or reads it out", () => {
  const { done, all } = actions();
  const message = { role: "assistant" as const, content: "**네**" };
  const items = chatMenuItems(message, "", all);
  assert.deepEqual(labels(items), ["답변 전체 복사", "음성으로 듣기", "-", "대화 압축 (/compact)", "새 대화 시작"]);
  find(items, "답변 전체 복사").onClick();
  find(items, "음성으로 듣기").onClick();
  assert.deepEqual(done, ["copy:**네**", "speak:**네**"]);
  assert.deepEqual(labels(chatMenuItems(message, "", { copy: all.copy })), ["답변 전체 복사"]);
});

test("a selection can be copied on its own, as it is", () => {
  const { done, all } = actions();
  const items = chatMenuItems({ role: "user", content: "a b c" }, " b", all);
  assert.deepEqual(labels(items).slice(0, 2), ["선택 영역 복사", "메시지 복사"]);
  find(items, "선택 영역 복사").onClick();
  assert.deepEqual(done, ["copy: b"]);
  assert.equal(labels(chatMenuItems(undefined, " \n", all)).includes("선택 영역 복사"), false);
});

test("the space around the messages is about the conversation", () => {
  const { all } = actions();
  assert.deepEqual(labels(chatMenuItems(undefined, "", all)), [
    "새 대화 시작",
    "대화 압축 (/compact)",
    "AI 역할 · 메모리 편집",
  ]);
  assert.deepEqual(labels(chatMenuItems(undefined, "", { ...all, persona: undefined })), [
    "새 대화 시작",
    "대화 압축 (/compact)",
  ]);
});

test("what cannot be done right now is disabled", () => {
  const { all } = actions();
  const items = chatMenuItems({ role: "assistant", content: "x" }, "", { ...all, speak: null, reset: null, compact: null });
  for (const label of ["음성으로 듣기", "대화 압축 (/compact)", "새 대화 시작"]) {
    assert.equal(find(items, label).disabled, true, label);
  }
  assert.ok(!find(items, "답변 전체 복사").disabled);
});

test("a message of files alone has no text to offer", () => {
  const { all } = actions();
  assert.deepEqual(labels(chatMenuItems({ role: "user", content: "" }, "", all)), [
    "대화 압축 (/compact)",
    "새 대화 시작",
  ]);
});

test("a message written again leaves its images behind and keeps the draft", () => {
  const image = { id: "1", name: "a.png", mime_type: "image/png", size_bytes: 1, path: "/a.png" };
  assert.equal(refillText({ content: "[Image #1] 이건 [Image #2] 뭐야", attachments: [image] }), "이건 [Image #2] 뭐야");
  assert.equal(refillText({ content: "[Image #1]" }), "[Image #1]");
  assert.equal(refillDraft(" \n", "다시"), "다시");
  assert.equal(refillDraft("쓰던 글 ", "다시"), "쓰던 글\n다시");
});

const tab = (id: string, kind: OpenTab["kind"] = "file"): OpenTab => ({ id, kind, path: `src/${id}`, label: id });
const TABS = [tab("a"), tab("b", "diff"), tab("c", "terminal"), tab("d")];

/** The menu of a tab, and the state that its choices lead to. */
function tabMenu(id: string | null, { tabs = TABS, activeId = null as string | null, local = true } = {}) {
  const result = { state: { tabs, activeId, revision: 0 } as ProjectTabs, did: [] as string[] };
  const items = tabMenuItems(tabs, id, {
    onClose: (closing) => void (result.state = closeTab(result.state, closing)),
    onCopyPath: (path) => void result.did.push(`copy:${path}`),
    onReveal: local ? (path) => void result.did.push(`reveal:${path}`) : undefined,
  });
  return { items, result, left: () => result.state.tabs.map((t) => t.id).join("") };
}

test("a tab offers only what there is to close", () => {
  const closing = ["탭 닫기", "다른 탭 모두 닫기", "오른쪽 탭 모두 닫기"];
  assert.deepEqual(labels(tabMenu("b").items), closing);
  assert.deepEqual(labels(tabMenu("c").items), closing);
  assert.deepEqual(labels(tabMenu("c", { tabs: [tab("c", "terminal")] }).items), ["탭 닫기"]);
  assert.deepEqual(labels(tabMenu(null).items), ["다른 탭 모두 닫기"]);
  assert.deepEqual(tabMenu(null, { tabs: [] }).items, []);
  assert.deepEqual(tabMenu("gone").items, []);
});

test("a file tab knows its path, and the Finder only shows local files", () => {
  const { items, result } = tabMenu("d");
  assert.deepEqual(labels(items).slice(0, 4), ["탭 닫기", "다른 탭 모두 닫기", "-", "경로 복사"]);
  assert.match(labels(items)[4]!, /에서 보기$/);
  find(items, "경로 복사").onClick();
  find(items, labels(items)[4]!).onClick();
  assert.deepEqual(result.did, ["copy:src/d", "reveal:src/d"]);
  assert.equal(labels(tabMenu("d", { local: false }).items).at(-1), "경로 복사");
});

test("closing several tabs leaves the right ones, and one of them on screen", () => {
  const choose = (id: string | null, label: string, activeId: string | null) => {
    const menu = tabMenu(id, { activeId });
    find(menu.items, label).onClick();
    return [menu.left(), menu.result.state.activeId];
  };
  assert.deepEqual(choose("b", "탭 닫기", "a"), ["acd", "a"]);
  assert.deepEqual(choose("b", "다른 탭 모두 닫기", "d"), ["b", "b"]);
  assert.deepEqual(choose("b", "다른 탭 모두 닫기", "a"), ["b", "b"]);
  assert.deepEqual(choose("b", "오른쪽 탭 모두 닫기", "d"), ["ab", "b"]);
  assert.deepEqual(choose("b", "오른쪽 탭 모두 닫기", null), ["ab", null]);
  assert.deepEqual(choose(null, "다른 탭 모두 닫기", "c"), ["", null]);
});
