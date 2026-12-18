import assert from "node:assert/strict";
import { after, test } from "node:test";
import { createServer } from "vite";
import type { CheckpointInfo } from "../src/types.ts";

// Preferences are applied to the page as soon as they are loaded.
Object.assign(globalThis, { document: { documentElement: { dataset: {}, style: {} }, body: { style: {} } } });
// Node cannot read TSX by itself, so Vite loads the modules.
const vite = await createServer({
  configFile: false,
  appType: "custom",
  logLevel: "error",
  optimizeDeps: { noDiscovery: true },
  server: { middlewareMode: true, ws: false, watch: null },
});
after(() => vite.close());

const { checkpointTime, newestFirst } = await vite.ssrLoadModule("/src/components/CheckpointPanel.tsx");
const { timezoneLabel } = await vite.ssrLoadModule("/src/components/UsageSettings.tsx");
const { api } = await vite.ssrLoadModule("/src/api.ts");

const checkpoint = (id: string, created_at: string): CheckpointInfo => ({
  id,
  project_id: "p",
  label: id,
  git_ref: `refs/kame/${id}`,
  head_sha: "0123456789",
  changed_files: 1,
  created_at,
});

test("time zones are named by their offset", () => {
  assert.equal(timezoneLabel(540), "KST");
  assert.equal(timezoneLabel(0), "UTC");
  assert.equal(timezoneLabel(-0), "UTC");
  assert.equal(timezoneLabel(60), "UTC+1");
  assert.equal(timezoneLabel(-300), "UTC-5");
  assert.equal(timezoneLabel(330), "UTC+5:30");
  assert.equal(timezoneLabel(-210), "UTC-3:30");
});

test("checkpoints are listed newest first, whatever their offset and precision", () => {
  const list = [
    checkpoint("old", "2026-01-01T09:00:00+09:00"),
    checkpoint("new", "2026-01-01T02:00:00.5Z"),
    checkpoint("middle", "2026-01-01T01:00:00Z"),
  ];
  assert.deepEqual(newestFirst(list).map((c: CheckpointInfo) => c.id), ["new", "middle", "old"]);
  assert.equal(list[0]!.id, "old");
});

test("today's checkpoints show the local clock, earlier ones the date too", () => {
  const now = new Date(2026, 0, 2, 18, 0);
  assert.equal(checkpointTime(new Date(2026, 0, 2, 14, 32).toISOString(), now), "14:32");
  const earlier = checkpointTime(new Date(2026, 0, 1, 14, 32).toISOString(), now);
  assert.match(earlier, /1월 1일.*14:32/);
  assert.equal(checkpointTime("?", now), "—");
});

test("requests follow the server's contract", async (t) => {
  const calls: string[] = [];
  t.mock.method(globalThis, "fetch", async (url: string, init: RequestInit) => {
    calls.push(`${init.method} ${new URL(url).pathname.replace("/api/v1", "")} ${init.body ?? ""}`.trim());
    return new Response("{}");
  });
  await api.listCheckpoints("p");
  await api.createCheckpoint("p", "백업");
  await api.createCheckpoint("p");
  await api.checkpointDiff("p", "c");
  await api.restoreCheckpoint("p", "c");
  assert.deepEqual(calls, [
    "GET /projects/p/checkpoints",
    'POST /projects/p/checkpoints {"label":"백업"}',
    "POST /projects/p/checkpoints {}",
    "GET /projects/p/checkpoints/c/diff",
    "POST /projects/p/checkpoints/c/restore",
  ]);
});

test("usage is asked for in the local time zone unless told otherwise", async (t) => {
  const offsets: (string | null)[] = [];
  t.mock.method(globalThis, "fetch", async (url: string) => {
    offsets.push(new URL(url).searchParams.get("tz_offset_minutes"));
    return new Response("{}");
  });
  await api.usageSince(new Date(), "day");
  await api.usageSince(new Date(), "day", -300);
  assert.deepEqual(offsets, [String(-new Date().getTimezoneOffset()), "-300"]);
});
