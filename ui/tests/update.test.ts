import assert from "node:assert/strict";
import { after, before, beforeEach, test } from "node:test";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer, type ViteDevServer } from "vite";
import type { ClusterUpdateStatus, NodeUpdateStatus } from "../src/api.ts";

let vite: ViteDevServer;
let updates: typeof import("../src/components/UpdateSettings.tsx");
let hub: typeof import("../src/components/Hub.tsx");
let bar: typeof import("../src/components/StatusBar.tsx");
let api: (typeof import("../src/api.ts"))["api"];

/** What the server answers, by method and path. */
let answers: Record<string, { status: number; body?: unknown }>;
let requests: { route: string; body?: unknown }[];

before(async () => {
  Object.assign(globalThis, {
    document: {
      documentElement: { dataset: {}, style: {} },
      body: { style: {} },
      createElement: () => ({ getContext: () => null }),
    },
    fetch: async (url: string, init: RequestInit) => {
      const route = `${init.method} ${new URL(url).pathname.replace("/api/v1", "")}`;
      requests.push({ route, body: init.body ? JSON.parse(init.body as string) : undefined });
      // An unknown route has no body.
      const { status, body } = answers[route] ?? { status: 404 };
      return new Response(body === undefined ? null : JSON.stringify(body), { status });
    },
  });
  vite = await createServer({
    server: { middlewareMode: true, ws: false, watch: null },
    appType: "custom",
    logLevel: "error",
    optimizeDeps: { noDiscovery: true },
  });
  const load = (path: string) => vite.ssrLoadModule(path) as Promise<any>;
  updates = await load("/src/components/UpdateSettings.tsx");
  hub = await load("/src/components/Hub.tsx");
  bar = await load("/src/components/StatusBar.tsx");
  ({ api } = await load("/src/api.ts"));
});
after(() => vite.close());
beforeEach(() => {
  answers = {};
  requests = [];
});

const node = (id: string, more: Partial<NodeUpdateStatus> = {}): NodeUpdateStatus => ({
  node_id: id,
  node_name: id,
  version: "0.1.0",
  git_sha: "ab8f7a4",
  built_at: "2026-01-01T12:00:00Z",
  os: "linux",
  arch: "x86_64",
  online: true,
  busy_turns: 0,
  running_workers: 0,
  update_available: true,
  latest_sha: "c0ffee1",
  updating: false,
  last_message: null,
  ...more,
});
const cluster = (...nodes: NodeUpdateStatus[]): ClusterUpdateStatus => ({
  hub_sha: "c0ffee1",
  hub_version: "0.1.0",
  nodes,
});
const noop = () => {};
const row = (status: NodeUpdateStatus, result?: object) =>
  renderToStaticMarkup(
    createElement(updates.NodeRow, {
      node: status,
      online: true,
      updates: {
        results: result ? { [status.node_id]: result } : {},
        pending: new Set<string>(),
        trigger: async () => ({ ok: true, message: "", busy: false }),
        dismiss: noop,
      } as never,
    }),
  );

test("outdated servers are counted, and none while nothing is known", () => {
  assert.equal(updates.outdatedCount(undefined), 0);
  assert.equal(updates.outdatedCount(cluster()), 0);
  assert.equal(
    updates.outdatedCount(cluster(node("a"), node("b", { update_available: false }), node("c", { online: false }))),
    2,
  );
});

test("only an idle, online and outdated server can be updated", () => {
  assert.equal(updates.updateBlocker(node("a")), undefined);
  assert.equal(updates.updateBlocker(node("a", { busy_turns: 1 })), "AI 작업 완료 후 업데이트하세요");
  assert.equal(updates.updateBlocker(node("a", { running_workers: 2 })), "AI 작업 완료 후 업데이트하세요");
  for (const more of [{ online: false }, { updating: true }, { update_available: false }]) {
    assert.notEqual(updates.updateBlocker(node("a", more)), undefined);
  }
});

test("updating all leaves out busy servers and takes the hub last", () => {
  const nodes = [
    node("hub"),
    node("mac"),
    node("busy", { busy_turns: 1 }),
    node("off", { online: false }),
    node("new", { update_available: false }),
    node("nas"),
  ];
  assert.deepEqual(updates.updatableNodes(nodes, "hub").map((n) => n.node_id), ["mac", "nas", "hub"]);
});

test("the status bar shows the pill only when there is something to update", () => {
  const pill = (count: number) => renderToStaticMarkup(createElement(bar.UpdatePill, { count, onOpen: noop }));
  assert.equal(pill(0), "");
  assert.match(pill(2), /↑ 업데이트 \(2\)/);
});

test("an older server without the endpoint is told apart from other failures", async () => {
  const missing = await api.clusterUpdateStatus().catch((e: unknown) => e);
  assert.equal(updates.isUnsupported(missing), true);
  answers["GET /update/cluster"] = { status: 500, body: { error: "고장" } };
  const broken = await api.clusterUpdateStatus().catch((e: unknown) => e);
  assert.equal(updates.isUnsupported(broken), false);
  assert.deepEqual(await updates.requestUpdate("nas", false, async () => undefined), {
    ok: false,
    message: updates.UNSUPPORTED,
    busy: false,
  });
});

test("an accepted update tells the message of the server", async () => {
  answers["POST /nodes/nas/update"] = { status: 200, body: { accepted: true, node_id: "nas", message: "시작" } };
  assert.deepEqual(await updates.requestUpdate("nas", false, async () => undefined), {
    ok: true,
    message: "시작",
    busy: false,
  });
  assert.deepEqual(requests, [{ route: "POST /nodes/nas/update", body: { force: false } }]);
});

test("only a refusal because of running work can be forced", async () => {
  const route = "POST /nodes/nas/update";
  const ask = (force: boolean, after: NodeUpdateStatus) =>
    updates.requestUpdate("nas", force, async () => cluster(after));
  answers[route] = { status: 409, body: { error: "지금은 안 됩니다" } };
  assert.deepEqual(await ask(false, node("nas", { busy_turns: 1 })), {
    ok: false,
    message: "지금은 안 됩니다",
    busy: true,
  });
  assert.equal((await ask(true, node("nas", { busy_turns: 1 }))).busy, false);
  assert.equal((await ask(false, node("nas"))).busy, false);
  // The work ended right after the refusal.
  answers[route] = { status: 409, body: { error: "AI 작업이 진행 중입니다" } };
  assert.equal((await ask(false, node("nas"))).busy, true);
});

test("a row shows the state of its server", () => {
  const button = (html: string) => html.match(/<button[^>]*aria-label="nas 업데이트"[^>]*>/)![0];
  const idle = row(node("nas"));
  assert.match(idle, /linux\/x86_64/);
  assert.match(idle, /업데이트 있음/);
  assert.match(idle, /대기 중/);
  assert.doesNotMatch(button(idle), /disabled=""/);
  const busy = row(node("nas", { busy_turns: 1 }));
  assert.match(busy, /AI 작업 중 — 안전 대기/);
  assert.match(busy, /title="AI 작업 완료 후 업데이트하세요"/);
  assert.match(button(busy), /disabled=""/);
  const updating = row(node("nas", { updating: true, last_message: "빌드 중" }));
  assert.match(updating, /업데이트 중\.\.\./);
  assert.match(updating, /빌드 중/);
  assert.match(row(node("nas", { update_available: false })), />최신</);
});

test("forcing is offered only after a refusal because of running work", () => {
  assert.doesNotMatch(row(node("nas", { busy_turns: 1 })), /강제 업데이트/);
  const refused = row(node("nas", { busy_turns: 1 }), { ok: false, message: "AI 작업 중", busy: true });
  assert.match(refused, /강제 업데이트/);
  const failed = row(node("nas"), { ok: false, message: "고장", busy: false });
  assert.match(failed, /고장/);
  assert.doesNotMatch(failed, /강제 업데이트/);
});

test("the menu of a server in the hub updates it unless it is offline", () => {
  let updated = 0;
  const item = (mode: "online" | "offline") =>
    hub
      .serverMenuItems({
        node: { id: "nas", name: "nas", os: "linux", is_main_host: false, mode, accent_color: "#fff" },
        online: true,
        onVisit: noop,
        onTerminal: noop,
        onAddProject: noop,
        onPing: noop,
        onSetMainHost: noop,
        onUpdate: () => void updated++,
        onServers: noop,
      })
      .find((i) => i.type !== "separator" && i.label === "서버 업데이트");
  const online = item("online");
  assert.ok(online && online.type !== "separator" && !online.disabled);
  online.onClick();
  assert.equal(updated, 1);
  const offline = item("offline");
  assert.ok(offline && offline.type !== "separator" && offline.disabled);
});
