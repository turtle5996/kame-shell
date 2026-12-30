import assert from "node:assert/strict";
import { after, test } from "node:test";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { fileURLToPath } from "node:url";
import { createServer } from "vite";
import type { Message, Session } from "../src/types.ts";

Object.assign(globalThis, { document: { documentElement: { dataset: {}, style: {} }, body: { style: {} } } });

const vite = await createServer({
  configFile: false,
  root: fileURLToPath(new URL("..", import.meta.url)),
  logLevel: "error",
  appType: "custom",
  server: { middlewareMode: true, ws: false, watch: null },
  optimizeDeps: { noDiscovery: true },
});
after(() => vite.close());

const {
  toDispatches,
  formatDispatchPrompt,
  previousUiCutoff,
  filterDispatchesSince,
  mergeChatTimeline,
} = (await vite.ssrLoadModule("/src/useDispatches.ts")) as typeof import("../src/useDispatches.ts");
const { DispatchExchange } = (await vite.ssrLoadModule("/src/components/Chat.tsx")) as typeof import("../src/components/Chat.tsx");

const baseSession = (busy: boolean, more: Partial<Session> = {}): Session => ({
  id: "sess-1",
  ai_profile_id: "ai-1",
  node_id: "node-1",
  project_id: null,
  worktree_id: null,
  model: null,
  effort: null,
  source: "voice",
  busy,
  busy_since: null,
  created_at: "2026-12-28T00:00:00Z",
  updated_at: "2026-12-28T00:00:00Z",
  ...more,
});

const msg = (id: string, role: "user" | "assistant", content: string, created_at = "2026-12-28T00:00:00Z"): Message => ({
  id,
  session_id: "sess-1",
  role,
  content,
  attachments: [],
  created_at,
});

test("toDispatches returns chronological exchanges and marks only the latest unanswered message as busy", () => {
  const dispatches = toDispatches(baseSession(true), [
    msg("u1", "user", "first unanswered", "2026-12-28T00:01:00Z"),
    msg("u2", "user", "second answered", "2026-12-28T00:02:00Z"),
    msg("a2", "assistant", "done", "2026-12-28T00:02:30Z"),
    msg("u3", "user", "third unanswered", "2026-12-28T00:03:00Z"),
    msg("u4", "user", "fourth running", "2026-12-28T00:04:00Z"),
  ]);

  assert.equal(dispatches.length, 4);
  assert.deepEqual(
    dispatches.map((d) => ({
      id: d.id,
      busy: d.busy,
      latestUnanswered: d.latestUnanswered,
      hasReply: d.reply !== undefined,
    })),
    [
      { id: "u1", busy: false, latestUnanswered: false, hasReply: false },
      { id: "u2", busy: false, latestUnanswered: false, hasReply: true },
      { id: "u3", busy: false, latestUnanswered: false, hasReply: false },
      { id: "u4", busy: true, latestUnanswered: true, hasReply: false },
    ],
  );
});

test("formatDispatchPrompt labels voice/ask instructions and unwraps computer task boilerplate", () => {
  assert.deepEqual(formatDispatchPrompt("voice", "테스트 실행해줘"), {
    label: "클로버 지시",
    body: "테스트 실행해줘",
  });
  assert.deepEqual(formatDispatchPrompt("ask", "빌드 확인 부탁"), {
    label: "외부 지시",
    body: "빌드 확인 부탁",
  });
  assert.deepEqual(
    formatDispatchPrompt(
      "voice",
      "[라이브 음성 컴퓨터 작업]\n실행 우선순위: 1) CLI/셸 명령\n결과는 핵심만 요약하라.\n\n요청: Safari 열어줘",
    ),
    {
      label: "클로버 · 컴퓨터 작업",
      body: "Safari 열어줘",
    },
  );
});

test("mergeChatTimeline interleaves UI messages and dispatches in chronological order", () => {
  const uiMessages = [
    msg("m1", "user", "안녕", "2026-12-28T01:00:00Z"),
    msg("m2", "assistant", "안녕하세요", "2026-12-28T01:00:10Z"),
    msg("m3", "user", "다음 작업", "2026-12-28T01:02:00Z"),
  ];
  const dispatches = toDispatches(baseSession(false), [
    msg("d1", "user", "중간 지시", "2026-12-28T01:01:00Z"),
    msg("da1", "assistant", "중간 완료", "2026-12-28T01:01:20Z"),
  ]);

  const timeline = mergeChatTimeline(uiMessages, dispatches);
  assert.deepEqual(
    timeline.map((item) => item.key),
    ["m1", "m2", "dispatch:d1", "m3"],
  );
});

test("previousUiCutoff and filterDispatchesSince keep pre-first-session dispatches and hide pre-reset dispatches", () => {
  const ui1 = baseSession(false, {
    id: "ui-1",
    source: "ui",
    created_at: "2026-12-28T01:00:00Z",
    updated_at: "2026-12-28T01:10:00Z",
  });
  const ui2 = baseSession(false, {
    id: "ui-2",
    source: "ui",
    created_at: "2026-12-28T02:00:00Z",
    updated_at: "2026-12-28T02:05:00Z",
  });

  assert.equal(previousUiCutoff([ui1], null, "node-1"), undefined);
  assert.equal(previousUiCutoff([ui2, ui1], null, "node-1"), "2026-12-28T01:10:00Z");

  const [oldDone, oldBusy, fresh] = toDispatches(baseSession(true), [
    msg("old-1", "user", "old", "2026-12-28T01:05:00Z"),
    msg("old-a", "assistant", "ok", "2026-12-28T01:05:10Z"),
    msg("fresh-1", "user", "new", "2026-12-28T02:01:00Z"),
    msg("fresh-a", "assistant", "ok", "2026-12-28T02:01:10Z"),
    msg("running-1", "user", "running", "2026-12-28T00:30:00Z"),
  ]);
  const kept = filterDispatchesSince([oldDone!, oldBusy!, fresh!], "2026-12-28T01:10:00Z");
  assert.deepEqual(
    kept.map((d) => d.id),
    ["running-1", "fresh-1"],
  );
});

test("DispatchExchange renders inline voice/external badge, streaming text, and cancel control", () => {
  const dispatch = toDispatches(baseSession(true), [msg("d1", "user", "릴리스 진행해줘")])[0]!;
  const html = renderToStaticMarkup(
    createElement(DispatchExchange, {
      dispatch,
      color: "#22c55e",
      busy: true,
      cancelling: false,
      partial: "현재 빌드 중입니다…",
      startedAt: Date.now() - 5000,
      onCancel: () => {},
      onDelete: () => {},
    }),
  );
  assert.match(html, /클로버 지시/);
  assert.match(html, /릴리스 진행해줘/);
  assert.match(html, /현재 빌드 중입니다/);
  assert.match(html, /응답 생성 중/);
  assert.match(html, /중단/);
});
