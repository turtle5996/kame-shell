import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import { test } from "node:test";
import type { ConnectionInfo } from "../src/connection.ts";
import type { Node } from "../src/types.ts";

// The sources leave out the extension of what they import, as Vite allows.
registerHooks({
  resolve: (specifier, context, next) =>
    next(/^\.\.?\/\w+$/.test(specifier) ? `${specifier}.ts` : specifier, context),
});
const { isDesktopFinderAvailable, isLocalProject, joinProjectPath, revealInFinder } = await import("../src/finder.ts");
const { findLocalNodeId, localConnection } = await import("../src/connection.ts");

const node = (id: string, name: string, address: string | null = null) => ({ id, name, address }) as Node;

test("joins the path of an entry to the root of its project", () => {
  assert.equal(joinProjectPath("/code/kame", "src/App.tsx"), "/code/kame/src/App.tsx");
  assert.equal(joinProjectPath("/code/kame/", "/src"), "/code/kame/src");
  assert.equal(joinProjectPath("/code/kame", ""), "/code/kame");
  assert.equal(joinProjectPath("/", "etc"), "/etc");
  assert.equal(joinProjectPath("C:\\code", "src/App.tsx"), "C:\\code\\src\\App.tsx");
  assert.equal(joinProjectPath("C:\\", "src\\a"), "C:\\src\\a");
  // A backslash is part of a name outside of Windows.
  assert.equal(joinProjectPath("/code", "a\\b"), "/code/a\\b");
});

test("only projects of this machine are local", () => {
  const nodes = [node("homeserver", "homeserver"), node("mac", "Mac")];
  assert.equal(isLocalProject("mac", nodes, "mac"), true);
  assert.equal(isLocalProject("homeserver", nodes, "mac"), false);
  assert.equal(isLocalProject("mac", nodes, null), false);
  assert.equal(isLocalProject("gone", nodes, "gone"), false);
});

test("this machine is found on the Main Host, whatever its id is there", () => {
  const local: ConnectionInfo = {
    ...localConnection("http://127.0.0.1:7878", "t"),
    local_node_id: "mac",
    local_node_name: "Mac",
    local_address: "100.64.0.9:7878",
  };
  const hub: ConnectionInfo = { ...local, url: "http://hub:7878", mode: "remote_hub" };
  // Its own server knows it by its id, also after it was renamed.
  assert.equal(findLocalNodeId(local, [node("mac", "Renamed")]), "mac");
  // By address, though another machine has its id and name.
  const twins = [node("mac", "Mac", "100.64.0.7:7878"), node("mac-2", "Mac", "http://100.64.0.9:7878/")];
  assert.equal(findLocalNodeId(hub, twins), "mac-2");
  assert.equal(findLocalNodeId(hub, [node("hub", "hub"), node("my-mac", "mac", "10.0.0.2:7878")]), "my-mac");
  // Not for sure, or not at all.
  assert.equal(findLocalNodeId({ ...hub, local_address: null }, twins), null);
  assert.equal(findLocalNodeId(hub, [node("mac", "Other")]), null);
  assert.equal(findLocalNodeId(localConnection("http://hub:7878", "t"), [node("mac", "Mac")]), null);
  assert.equal(findLocalNodeId(undefined, []), null);
});

test("the desktop shell is asked, and its reason for a failure is kept", async () => {
  assert.equal(isDesktopFinderAvailable(), false);
  const asked: unknown[] = [];
  let failure: string | undefined;
  Object.assign(globalThis, {
    isTauri: true,
    window: {
      __TAURI_INTERNALS__: {
        invoke: async (command: string, args: unknown) => {
          asked.push([command, args]);
          if (failure) throw failure;
        },
      },
    },
  });
  assert.equal(isDesktopFinderAvailable(), true);
  await revealInFinder("/code/kame");
  assert.deepEqual(asked, [["reveal_in_finder", { path: "/code/kame" }]]);
  failure = "이 컴퓨터에서 찾을 수 없습니다: /x";
  await assert.rejects(revealInFinder("/x"), { message: failure });
});
