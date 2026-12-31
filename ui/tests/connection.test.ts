import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import { beforeEach, test } from "node:test";
import type { ConnectionInfo, LiveCallServer } from "../src/connection.ts";
import type { Node } from "../src/types.ts";

// The sources leave out the extension of what they import, as Vite allows.
registerHooks({
  resolve: (specifier, context, next) =>
    next(/^\.\.?\/\w+$/.test(specifier) ? `${specifier}.ts` : specifier, context),
});

const HUB: ConnectionInfo = {
  url: "http://hub:7878",
  token: "hub-token",
  local_url: "http://127.0.0.1:7878",
  local_token: "local-token",
  remote_url: "http://hub:7878",
  remote_token: "hub-token",
  hub_name: "myserver",
  mode: "remote_hub",
};
const FALLBACK: ConnectionInfo = {
  ...HUB,
  url: HUB.local_url,
  token: HUB.local_token,
  mode: "standalone_fallback",
};

/** Stands in for the desktop shell. */
let resolved: ConnectionInfo | Promise<ConnectionInfo> = HUB;
Object.assign(globalThis, {
  isTauri: true,
  window: { __TAURI_INTERNALS__: { invoke: async () => resolved } },
});
let respond: (url: string, init: RequestInit) => unknown = () => [];
const requests: string[] = [];
globalThis.fetch = (async (url: string, init: RequestInit = {}) => {
  const token = new Headers(init.headers).get("Authorization");
  requests.push(`${init.method ?? "GET"} ${url} ${token}`);
  return Response.json(await respond(url, init));
}) as typeof fetch;

const { api, getConnectionGeneration, getConnectionInfo, onConnectionChange, ...switches } = await import("../src/api.ts");
const { findSameNode, isReachable, localConnection, watchHub } = await import("../src/connection.ts");

beforeEach(async () => {
  resolved = HUB;
  respond = () => [];
  await api.nodes();
  await switches.recheckConnection();
  requests.length = 0;
});

test("requests go to the server that is in use", async () => {
  await api.projects();
  assert.equal(switches.switchToLocalFallback(), true);
  assert.deepEqual(getConnectionInfo(), FALLBACK);
  await api.projects();
  assert.equal(switches.switchToRemoteHub("http://other:1", "t", "other"), true);
  assert.equal(getConnectionInfo()?.local_url, HUB.local_url);
  await api.projects();
  assert.deepEqual(requests, [
    "GET http://hub:7878/api/v1/projects Bearer hub-token",
    "GET http://127.0.0.1:7878/api/v1/projects Bearer local-token",
    "GET http://other:1/api/v1/projects Bearer t",
  ]);
});

test("a recheck switches only when the server differs", async () => {
  const seen: boolean[] = [];
  const stop = onConnectionChange((switched) => seen.push(switched));
  const before = getConnectionGeneration();
  assert.equal(await switches.recheckConnection(), false);
  assert.equal(getConnectionGeneration(), before);
  resolved = FALLBACK;
  assert.equal(await switches.recheckConnection(), true);
  // The same server, now as the Main Host itself.
  resolved = localConnection(HUB.local_url, HUB.local_token);
  assert.equal(await switches.recheckConnection(), false);
  assert.equal(getConnectionInfo()?.mode, "local");
  assert.equal(getConnectionGeneration(), before + 1);
  assert.deepEqual(seen, [false, true, false]);
  stop();
});

test("a background recheck leaves losing and finding the Main Host to others", async () => {
  resolved = FALLBACK;
  assert.equal(await switches.recheckConnection(true), false);
  assert.equal(getConnectionInfo()?.mode, "remote_hub");
  resolved = { ...HUB, url: "http://new:1", remote_url: "http://new:1" };
  assert.equal(await switches.recheckConnection(true), true);
});

test("a recheck does not undo a switch made meanwhile", async () => {
  const shell = Promise.withResolvers<ConnectionInfo>();
  resolved = shell.promise;
  const recheck = switches.recheckConnection();
  await new Promise((resolve) => setTimeout(resolve));
  switches.switchToLocalFallback();
  shell.resolve(HUB);
  assert.equal(await recheck, false);
  assert.equal(getConnectionInfo()?.mode, "standalone_fallback");
});

test("reads of a lost server are answered by the next one, writes are not repeated", async () => {
  const hanging = (init: RequestInit) =>
    new Promise((_, reject) => init.signal?.addEventListener("abort", () => reject(init.signal?.reason)));
  const write = Promise.withResolvers<unknown>();
  respond = (url, init) =>
    url.startsWith(HUB.local_url) ? [{ id: "mine" }] : init.method === "GET" ? hanging(init) : write.promise;
  const read = api.nodes();
  const compact = api.compactSession("s");
  await new Promise((resolve) => setTimeout(resolve));
  switches.switchToLocalFallback();
  assert.deepEqual(await read, [{ id: "mine" }]);
  write.reject(new Error("gone"));
  await assert.rejects(compact, /gone/);
  assert.equal(requests.filter((r) => r.startsWith("POST")).length, 1);
});

const node = (id: string, name: string, address: string | null = null) => ({ id, name, address }) as Node;

test("the Main Host is also told to this machine, under its own id there", async () => {
  respond = () => [node("nas", "Other", "10.0.0.1:1"), node("nas-2", "NAS", "10.0.0.2:1")];
  assert.equal(await switches.syncMainHostToLocal(node("nas", "NAS", "10.0.0.2:1")), true);
  assert.deepEqual(requests, [
    "GET http://127.0.0.1:7878/api/v1/nodes Bearer local-token",
    "POST http://127.0.0.1:7878/api/v1/nodes/nas-2/set-main Bearer local-token",
  ]);
  assert.equal(await switches.syncMainHostToLocal(node("x", "X")), false);
  assert.equal(findSameNode(node("a", "A"), [node("b", "B"), node("a", "A")])?.id, "a");
});

test("a server is reachable only if it takes the token", async () => {
  assert.equal(await isReachable("http://hub", "t"), true);
  respond = (url) => {
    if (url.endsWith("/node")) throw new Error("401");
    return {};
  };
  assert.equal(await isReachable("http://hub", "t"), false);
  assert.equal(await isReachable("http://hub"), true);
});

test("the Main Host is given up after several failures in a row", async () => {
  const answers = [false, false, false, false, true, false, false, false, false, false, false];
  let probes = 0;
  let asked = 0;
  await new Promise<void>((resolve) => {
    watchHub({
      interval: 1,
      probe: async () => answers[probes++] ?? false,
      onLost: async () => {
        // At first there is nothing to fall back to.
        if (++asked === 1) return false;
        resolve();
        return true;
      },
    });
  });
  await new Promise((resolve) => setTimeout(resolve, 10));
  assert.deepEqual([probes, asked], [11, 2]);
});

test("a live call goes to the chosen server, with the ids that one knows", async () => {
  resolved = { ...HUB, local_node_id: "mac-here", local_node_name: "Mac" };
  await switches.recheckConnection();
  const context = { nodeId: "nas", deviceNodeId: "mac-there", projectId: "p" };
  const open = async (choice?: LiveCallServer) => {
    const { host, searchParams: query } = new URL(await switches.liveVoiceUrl(context, choice));
    return [host, query.get("token"), query.get("node_id"), query.get("device_node_id"), query.get("project_id")];
  };
  const onHub = ["hub:7878", "hub-token", "nas", "mac-there", "p"];
  const here = ["127.0.0.1:7878", "local-token", "mac-here", "mac-here", null];
  assert.deepEqual(await open(), onHub);
  assert.deepEqual(await open("hub"), onHub);
  assert.deepEqual(await open("local"), here);

  respond = (url) => {
    if (url.startsWith("http://hub")) throw new Error("away");
    return [];
  };
  assert.deepEqual(await open("auto"), here);
  assert.deepEqual(await open("hub"), onHub);

  // Chosen explicitly, the hub is asked for its own id of this machine.
  switches.switchToLocalFallback();
  respond = () => [node("mac-there", "Mac")];
  assert.deepEqual(await open("hub"), ["hub:7878", "hub-token", "mac-there", "mac-there", null]);
});

test("the looks of the character are also saved on this machine", async () => {
  await api.saveVoiceSettings({ live_character_name: "n" });
  assert.equal(requests.length, 1);
  requests.length = 0;
  await api.saveVoiceSettings({ live_character_appearance: "a" });
  assert.deepEqual(requests, [
    "PUT http://hub:7878/api/v1/voice/settings Bearer hub-token",
    "PUT http://127.0.0.1:7878/api/v1/voice/settings Bearer local-token",
  ]);
});

test("a live call URL carries the call id only when there is one", async () => {
  const id = async (callId?: string) =>
    new URL(await switches.liveVoiceUrl({ callId }, "hub")).searchParams.get("call_id");
  assert.equal(await id("call-1"), "call-1");
  assert.equal(await id(""), null);
  assert.equal(await id(), null);
});
