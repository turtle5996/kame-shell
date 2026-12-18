import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import { test } from "node:test";
import type { PermissionRequest, WorkerInfo } from "../src/types.ts";

// The sources leave out the extension of what they import, as Vite allows.
registerHooks({
  resolve: (specifier, context, next) =>
    next(/^\.\.?\/\w+$/.test(specifier) ? `${specifier}.ts` : specifier, context),
});
const {
  applyDecision,
  formatElapsed,
  pendingPermissions,
  syncedList,
  upsertById,
  visibleWorkers,
  workerElapsed,
  workerState,
  workerSummary,
} = await import("../src/useWorkers.ts");
const { replyDuration } = await import("../src/useChat.ts");

const NOW = Date.parse("2026-01-01T12:00:00Z");
const ago = (minutes: number) => new Date(NOW - minutes * 60_000).toISOString();

const worker = (id: string, more: Partial<WorkerInfo> = {}): WorkerInfo => ({
  id,
  title: id,
  status: "running",
  node_id: "n",
  ai_profile_id: "a",
  started_at: ago(60),
  ...more,
});
const request = (id: string, more: Partial<PermissionRequest> = {}): PermissionRequest => ({
  id,
  session_id: "s",
  node_id: "n",
  ai_profile_id: "a",
  tool_name: "Bash",
  prompt: "",
  status: "pending",
  created_at: ago(1),
  ...more,
});
const ids = (all: { id: string }[]) => all.map((item) => item.id);

test("elapsed time is told in at most two units", () => {
  assert.equal(formatElapsed(0), "0s");
  assert.equal(formatElapsed(12_900), "12s");
  assert.equal(formatElapsed(60_000), "1m 00s");
  assert.equal(formatElapsed(65_000), "1m 05s");
  assert.equal(formatElapsed(62 * 60_000), "1h 02m");
  assert.equal(formatElapsed(-5_000), "0s");
});

test("a reply tells how long it took from two seconds on", () => {
  assert.equal(replyDuration(undefined), undefined);
  assert.equal(replyDuration(1_999), undefined);
  assert.equal(replyDuration(2_000), "2s");
  assert.equal(replyDuration(84_000), "1m 24s");
});

test("the timer stops when the worker does", () => {
  assert.equal(workerElapsed(worker("w", { started_at: ago(2) }), NOW), "2m 00s");
  const done = worker("w", { status: "done", started_at: ago(5), finished_at: ago(4) });
  assert.equal(workerElapsed(done, NOW), "1m 00s");
  assert.equal(workerElapsed(worker("w", { status: "failed" }), NOW), undefined);
  assert.equal(workerElapsed(worker("w", { started_at: "?" }), NOW), undefined);
});

test("running and recently finished workers are shown, oldest first", () => {
  const all = [
    worker("new", { started_at: ago(1), project_id: "p" }),
    worker("old", { started_at: ago(600) }),
    worker("recent", { status: "failed", finished_at: ago(14), project_id: "p" }),
    worker("past", { status: "done", finished_at: ago(15), project_id: "p" }),
  ];
  assert.deepEqual(ids(visibleWorkers(all, null, NOW)), ["old", "recent", "new"]);
  assert.deepEqual(ids(visibleWorkers(all, "p", NOW)), ["old", "recent", "new"]);
});

test("a project shows its own workers and those of no project", () => {
  const all = [
    worker("own", { project_id: "p", started_at: ago(4) }),
    worker("null", { project_id: null, started_at: ago(3) }),
    worker("absent", { started_at: ago(2) }),
    worker("other", { project_id: "q", started_at: ago(1) }),
  ];
  assert.deepEqual(ids(visibleWorkers(all, "p", NOW)), ["own", "null", "absent"]);
  assert.deepEqual(ids(visibleWorkers(all, null, NOW)), ["own", "null", "absent", "other"]);
});

test("the summary counts what is running, or how it ended", () => {
  const done = worker("d", { status: "done" });
  const failed = worker("f", { status: "failed" });
  assert.equal(workerSummary([worker("a"), worker("b"), done]), "워커 2개 작업 중");
  assert.equal(workerSummary([done, done]), "워커 2개 완료");
  assert.equal(workerSummary([done, failed]), "워커 1개 완료 · 1개 실패");
  assert.equal(workerState({ status: "cancelled" }), "canceled");
  assert.equal(workerState({ status: "something new" }), "running");
});

test("a decision settles one pending request for good", () => {
  const all = [request("1"), request("2"), request("3", { session_id: "other" })];
  assert.deepEqual(ids(pendingPermissions(all, "s")), ["1", "2"]);
  assert.deepEqual(pendingPermissions(all, undefined), []);
  const allowed = applyDecision(all, "1", "allow");
  assert.equal(allowed[0]?.status, "allowed");
  assert.deepEqual(ids(pendingPermissions(allowed, "s")), ["2"]);
  assert.equal(applyDecision(allowed, "1", "deny")[0]?.status, "allowed");
  assert.equal(applyDecision(all, "2", "always_allow")[1]?.status, "always_allowed");
  assert.equal(applyDecision(all, "2", "deny")[1]?.status, "denied");
});

test("an event that arrives during a request outlives its older answer", async () => {
  let answer = (_: WorkerInfo[]) => {};
  let shown: WorkerInfo[] = [];
  const list = syncedList<WorkerInfo>(
    () => new Promise((resolve) => (answer = resolve)),
    (all) => (shown = all),
  );
  const loading = list.load();
  list.change((all) => upsertById(all, worker("w", { status: "done" })));
  answer([worker("w"), worker("v")]);
  await loading;
  assert.deepEqual(shown.map((w) => [w.id, w.status]), [["w", "done"], ["v", "running"]]);
});

test("a server without the list is not asked again by itself", async () => {
  const failing = (message: string) =>
    syncedList<WorkerInfo>(() => Promise.reject(new Error(message)), () => assert.fail());
  const missing = failing("HTTP 404");
  await missing.load();
  assert.equal(missing.failed(), false);
  assert.equal(missing.missing(), true);
  const offline = failing("Failed to fetch");
  await offline.load();
  assert.equal(offline.failed(), true);
  assert.equal(offline.missing(), false);
});
