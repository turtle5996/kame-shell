import assert from "node:assert/strict";
import { after, test } from "node:test";
import { fileURLToPath } from "node:url";
import { createServer } from "vite";
import type { Message, Session } from "../src/types.ts";

const vite = await createServer({
  configFile: false,
  root: fileURLToPath(new URL("..", import.meta.url)),
  logLevel: "error",
  appType: "custom",
  server: { middlewareMode: true, ws: false, watch: null },
  optimizeDeps: { noDiscovery: true },
});
after(() => vite.close());

const { toDispatches } = (await vite.ssrLoadModule("/src/useDispatches.ts")) as typeof import("../src/useDispatches.ts");

const baseSession = (busy: boolean): Session => ({
  id: "sess-1",
  ai_profile_id: "ai-1",
  node_id: "node-1",
  project_id: null,
  worktree_id: null,
  title: null,
  model: null,
  effort: null,
  source: "voice",
  busy,
  busy_since: null,
  created_at: "2026-12-28T00:00:00Z",
  updated_at: "2026-12-28T00:00:00Z",
});

const msg = (id: string, role: "user" | "assistant", content: string): Message => ({
  id,
  session_id: "sess-1",
  role,
  content,
  attachments: [],
  created_at: "2026-12-28T00:00:00Z",
});

test("toDispatches marks only the latest unanswered user message as busy", () => {
  const dispatches = toDispatches(baseSession(true), [
    msg("u1", "user", "first unanswered"),
    msg("u2", "user", "second answered"),
    msg("a2", "assistant", "done"),
    msg("u3", "user", "third unanswered"),
    msg("u4", "user", "fourth running"),
  ]);

  assert.equal(dispatches.length, 4);
  assert.deepEqual(
    dispatches.map((d) => ({ id: d.id, busy: d.busy, hasReply: d.reply !== undefined })),
    [
      { id: "u4", busy: true, hasReply: false },
      { id: "u3", busy: false, hasReply: false },
      { id: "u2", busy: false, hasReply: true },
      { id: "u1", busy: false, hasReply: false },
    ],
  );
});
