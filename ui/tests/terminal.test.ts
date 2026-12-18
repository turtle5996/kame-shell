import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import { test } from "node:test";
import { closeTab, NO_TABS, openTab, TERMINAL_TAB } from "../src/openTabs.ts";

// The sources leave out the extension of what they import, as Vite allows.
registerHooks({
  resolve: (specifier, context, next) =>
    next(/^\.\.?\/\w+$/.test(specifier) ? `${specifier}.ts` : specifier, context),
});
const { api, call, switchToRemoteHub } = await import("../src/api.ts");

const file = (path: string) => ({ kind: "file" as const, path, label: path });

test("the terminal address follows the connection in use", async (t) => {
  assert.equal(api.terminalWsUrl("n"), "", "nothing is known before connecting");

  t.mock.method(globalThis, "fetch", async () => new Response("[]"));
  await call("GET", "/nodes");
  assert.equal(api.terminalWsUrl("n"), "ws://127.0.0.1:7878/ws/nodes/n/terminal?token=");

  switchToRemoteHub("https://hub.example:8443", "a b&c", "hub");
  const url = new URL(
    api.terminalWsUrl("game pc/1", { projectId: "p", worktreeId: "w&1", cols: 120, rows: 36 }),
  );
  assert.equal(url.origin, "wss://hub.example:8443");
  assert.equal(url.pathname, "/ws/nodes/game%20pc%2F1/terminal");
  assert.deepEqual(Object.fromEntries(url.searchParams), {
    token: "a b&c",
    project_id: "p",
    worktree_id: "w&1",
    cols: "120",
    rows: "36",
  });
});

test("a workspace has one terminal, next to its files", () => {
  let state = [file("a"), TERMINAL_TAB, file("b"), TERMINAL_TAB].reduce(openTab, NO_TABS);
  assert.deepEqual(state.tabs.map((t) => t.kind), ["file", "terminal", "file"]);
  assert.equal(state.activeId, TERMINAL_TAB.id);

  // Behind the chat it stays open, which keeps its shell running.
  state = { ...state, activeId: null };
  assert.ok(state.tabs.some((t) => t.id === TERMINAL_TAB.id));

  state = closeTab(openTab(state, TERMINAL_TAB), TERMINAL_TAB.id);
  assert.deepEqual(state.tabs.map((t) => t.path), ["a", "b"]);
  assert.equal(state.activeId, "file:b");
});

test("closing a terminal that is alone leads to the chat", () => {
  assert.equal(closeTab(openTab(NO_TABS, TERMINAL_TAB), TERMINAL_TAB.id).activeId, null);
});
