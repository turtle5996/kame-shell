import assert from "node:assert/strict";
import { after, test } from "node:test";
import { fileURLToPath } from "node:url";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer } from "vite";
import type { ClientEvent, Session, TurnState } from "../src/types.ts";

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

const load = (path: string) => vite.ssrLoadModule(path);
const { NO_TURNS, nextTurn, promoteQueued, resumeTurn, statusesOf, withSessions, withTurn, withVisit } = (await load(
  "/src/useChat.ts",
)) as typeof import("../src/useChat.ts");
const { QueuedMessages } = (await load("/src/components/ChatComposer.tsx")) as typeof import("../src/components/ChatComposer.tsx");
const { workspaceKey } = (await load("/src/useWorktrees.ts")) as typeof import("../src/useWorktrees.ts");
const { StatusMark } = (await load("/src/components/Sidebar.tsx")) as typeof import("../src/components/Sidebar.tsx");

const turn = (status: TurnState["status"], more: Partial<TurnState> = {}): TurnState => ({
  session_id: "s",
  project_id: "p",
  worktree_id: "w",
  status,
  ...more,
});
const session = (id: string, more: Partial<Session> = {}): Session => ({
  id,
  ai_profile_id: "a",
  node_id: "n",
  project_id: "p",
  model: null,
  ...more,
});
const START = "2026-01-01T00:00:00Z";
const start = Date.parse(START);

test("each checkout of a project has a status of its own", () => {
  assert.equal(workspaceKey("p", null), workspaceKey("p"));
  assert.notEqual(workspaceKey("p", "w"), workspaceKey("p"));
  let book = withTurn(NO_TURNS, turn("running", { started_at: START }));
  book = withTurn(book, turn("done", { session_id: "t", worktree_id: null }));
  assert.deepEqual(statusesOf(book), {
    [workspaceKey("p", "w")]: { status: "running", startedAt: START },
    [workspaceKey("p")]: { status: "done" },
  });
  assert.equal(withTurn(book, turn("running", { project_id: null })), book);
});

test("a running turn ends as done or error, and a new one replaces that", () => {
  const key = workspaceKey("p", "w");
  for (const status of ["done", "error"] as const) {
    const ended = withTurn(withTurn(NO_TURNS, turn("running")), turn(status));
    assert.deepEqual(statusesOf(ended), { [key]: { status } });
    const again = withTurn(ended, turn("running"));
    assert.equal(statusesOf(again)[key]?.status, "running");
  }
});

test("a workspace is running until all of its sessions have ended", () => {
  const key = workspaceKey("p", "w");
  let book = withTurn(withTurn(NO_TURNS, turn("running")), turn("running", { session_id: "t" }));
  book = withTurn(book, turn("done"));
  assert.equal(statusesOf(book)[key]?.status, "running");
  book = withTurn(book, turn("done", { session_id: "t" }));
  assert.equal(statusesOf(book)[key]?.status, "done");
});

test("a visit clears how it ended, but not that it is running", () => {
  const key = workspaceKey("p", "w");
  for (const status of ["done", "error"] as const) {
    const ended = withTurn(NO_TURNS, turn(status));
    assert.equal(withVisit(ended, workspaceKey("p")), ended);
    assert.deepEqual(statusesOf(withVisit(ended, key)), {});
  }
  const running = withTurn(NO_TURNS, turn("running"));
  assert.equal(withVisit(running, key), running);
});

test("the list of sessions tells what is running, unless an event was newer", () => {
  const sessions = [
    session("main", { busy: true, busy_since: START }),
    session("idle", { worktree_id: "idle", busy: false }),
    session("old", { worktree_id: "old" }),
    session("hub", { project_id: null, busy: true }),
    session("s", { worktree_id: "w", busy: true }),
  ];
  // "gone" ended while disconnected; "s" ended after the list was asked for.
  let book = withTurn(NO_TURNS, turn("running", { session_id: "gone", worktree_id: "gone" }));
  book = withTurn(book, turn("done"));
  assert.deepEqual(statusesOf(withSessions(book, sessions, new Set(["s"]))), {
    [workspaceKey("p")]: { status: "running", startedAt: START },
    [workspaceKey("p", "w")]: { status: "done" },
  });
  const started = withTurn(NO_TURNS, turn("running"));
  assert.equal(
    statusesOf(withSessions(started, [session("s", { worktree_id: "w", busy: false })], new Set(["s"])))[
      workspaceKey("p", "w")
    ]?.status,
    "running",
  );
});

test("a busy session is picked up with its start and the text so far", () => {
  const now = start + 30_000;
  const busy = { busy: true, busy_since: START };
  assert.deepEqual(resumeTurn(busy, undefined, 0, now), { startedAt: start, text: "" });
  assert.deepEqual(resumeTurn({ busy: true }, undefined, 0, now), { startedAt: now, text: "" });
  // The clock of the server is ahead.
  assert.equal(resumeTurn(busy, undefined, 0, start - 5)?.startedAt, start - 5);
  assert.equal(resumeTurn({ busy: false }, undefined, 0, now), null);
  assert.equal(resumeTurn({}, undefined, 0, now), undefined);

  const events: ClientEvent[] = [
    { type: "turn.state", data: turn("running", { started_at: START }) },
    { type: "message.delta", data: { session_id: "s", message_id: "m", text: "안녕" } },
    { type: "message.delta", data: { session_id: "s", message_id: "m", text: "하세요" } },
  ];
  const live = events.reduce<ReturnType<typeof nextTurn>>((t, e, n) => nextTurn(t, e, n + 1, now), undefined);
  assert.deepEqual(live, { running: true, startedAt: start, text: "안녕하세요", seq: 3 });
  assert.deepEqual(resumeTurn(busy, live, 3, now), { startedAt: start, text: "안녕하세요" });
  // It ended while nobody was told.
  assert.equal(resumeTurn({ busy: false }, live, 3, now), null);
  // It started after the server had answered.
  assert.equal(resumeTurn({ busy: false }, live, 0, now)?.text, "안녕하세요");
  // It ended after the server had answered.
  for (const status of ["done", "error"] as const) {
    const ended = nextTurn(live, { type: "turn.state", data: turn(status) }, 4, now);
    assert.equal(resumeTurn(busy, ended, 3, now), null);
  }
  // Nothing of an earlier reply is shown with the next one.
  assert.equal(nextTurn(live, events[0]!, 5, now)?.text, "");
});

test("the marks of the sidebar say what they mean", () => {
  const html = (status?: "running" | "done" | "error") => renderToStaticMarkup(createElement(StatusMark, { status }));
  assert.equal(html(), "");
  assert.match(html("running"), /title="AI 작업 중".*class="block spinner"/);
  assert.match(html("done"), /title="작업 완료"/);
  assert.match(html("error"), /title="작업 오류"/);
  for (const status of ["done", "error"] as const) assert.doesNotMatch(html(status), /spinner/);
});

test("promoteQueued moves the chosen item to the front without mutating the input", () => {
  const q = [
    { id: "q1", content: "first", files: [] },
    { id: "q2", content: "second", files: [] },
    { id: "q3", content: "third", files: [] },
  ];
  assert.deepEqual(
    promoteQueued(q, "q3").map((item) => item.id),
    ["q3", "q1", "q2"],
  );
  assert.deepEqual(
    promoteQueued(q, "q1").map((item) => item.id),
    ["q1", "q2", "q3"],
  );
  assert.deepEqual(
    promoteQueued(q, "missing").map((item) => item.id),
    ["q1", "q2", "q3"],
  );
  assert.deepEqual(
    q.map((item) => item.id),
    ["q1", "q2", "q3"],
  );
});

test("QueuedMessages offers immediate send while busy and resume when held", () => {
  const noop = () => undefined;
  const queue = [{ id: "q1", content: "추가 지시", files: [] }];
  const busyHtml = renderToStaticMarkup(
    createElement(QueuedMessages, {
      queue,
      busy: true,
      held: false,
      canSendNow: true,
      onEdit: noop,
      onRemove: noop,
      onResume: noop,
      onSendNow: noop,
    }),
  );
  assert.match(busyHtml, /지금 보내기/);
  assert.doesNotMatch(busyHtml, /이어서 보내기/);

  const heldHtml = renderToStaticMarkup(
    createElement(QueuedMessages, {
      queue,
      busy: false,
      held: true,
      canSendNow: true,
      onEdit: noop,
      onRemove: noop,
      onResume: noop,
      onSendNow: noop,
    }),
  );
  assert.match(heldHtml, /이어서 보내기/);
});
