import assert from "node:assert/strict";
import { test } from "node:test";
import { isOffered, toSystems, withMainHost } from "../src/systems.ts";
import type { AiProfile, Node } from "../src/types.ts";

const node = (id: string, is_main_host: boolean, primary_ai_profile_id: string | null) =>
  ({ id, name: id, is_main_host, primary_ai_profile_id }) as Node;
const ai = (id: string, provider: string, default_node_id: string | null) =>
  ({ id, name: id, provider, default_node_id }) as AiProfile;

const profiles = [
  ai("antigravity", "agy-cli", "mac"),
  ai("claude", "claude-cli", "mac"),
  ai("gemini", "gemini-cli", "mac"),
  ai("gemini-api", "google", "mac"),
  ai("myserver:claude", "claude-cli", "myserver"),
];
const layout = (nodes: Node[], all = profiles) =>
  Object.fromEntries(
    toSystems(nodes, all).map((s) => [s.node.id, [s.sun?.id, ...s.planets.map((p) => p.id)]]),
  );
const expected = { mac: ["claude", "antigravity"], myserver: ["myserver:claude"] };

test("changing the Main Host moves no AI and hides Gemini", () => {
  for (const remoteIsMain of [false, true]) {
    const nodes = [
      node("mac", !remoteIsMain, "claude"),
      node("myserver", remoteIsMain, "myserver:claude"),
    ];
    assert.deepEqual(layout(nodes), expected);
    assert.equal(toSystems(nodes, profiles)[0]?.node.id, remoteIsMain ? "myserver" : "mac");
  }
});

test("an AI without a server never lands on a remote Main Host", () => {
  const nodes = [node("mac", false, "claude"), node("myserver", true, "myserver:claude")];
  assert.deepEqual(layout(nodes, [...profiles, ai("old", "claude-cli", null)]), expected);
});

test("neither Gemini nor another server's AI becomes the main AI", () => {
  const nodes = [node("mac", false, "gemini"), node("myserver", true, "claude")];
  assert.deepEqual(layout(nodes), { ...expected, mac: ["antigravity", "claude"] });
});

test("another server can take the place of the Main Host", () => {
  const nodes = [node("hub", true, null), node("mac", false, null)];
  assert.deepEqual(withMainHost(nodes, "mac").map((n) => n.is_main_host), [false, true]);
  assert.equal(withMainHost(nodes, undefined), nodes);
  assert.equal(withMainHost(nodes, "gone"), nodes);
});

test("copies of an AI with two servers in their id are left out", () => {
  const ghost = ai("myserver:mac:claude", "claude-cli", "myserver");
  const nodes = [node("mac", true, "claude"), node("myserver", false, ghost.id)];
  assert.deepEqual(layout(nodes, [ghost, ...profiles]), expected);
  assert.deepEqual([ghost, ai("myserver:claude", "claude-cli", "myserver")].map(isOffered), [false, true]);
});
