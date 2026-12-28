import assert from "node:assert/strict";
import { test } from "node:test";
import { diffGutters, diffRuns } from "../src/diff.ts";
import { fileKind, mediaPreview } from "../src/fileKind.ts";
import { insertMention } from "../src/mention.ts";
import { BROWSER_TAB, closeTab, NO_TABS, openTab, TERMINAL_TAB } from "../src/openTabs.ts";

const file = (path: string) => ({ kind: "file" as const, path, label: path });

test("an open file gets its tab back instead of a second one", () => {
  const state = [file("a"), file("b"), file("a")].reduce(openTab, NO_TABS);
  assert.deepEqual(state.tabs.map((t) => t.path), ["a", "b"]);
  assert.equal(state.activeId, "file:a");
});

test("closing the tab on screen shows its neighbor, and the chat after the last", () => {
  let state = [file("a"), file("b"), file("c"), file("b")].reduce(openTab, NO_TABS);
  state = closeTab(state, "file:b");
  assert.equal(state.activeId, "file:c");
  assert.equal(closeTab(state, "file:a").activeId, "file:c");
  state = closeTab(state, "file:c");
  assert.equal(state.activeId, "file:a");
  assert.equal(closeTab(state, "file:a").activeId, null);
});

test("the browser has one tab, which the header button brings back", () => {
  let state = [BROWSER_TAB, file("a"), TERMINAL_TAB, BROWSER_TAB].reduce(openTab, NO_TABS);
  assert.deepEqual(state.tabs.map((t) => t.kind), ["browser", "file", "terminal"]);
  assert.equal(state.activeId, BROWSER_TAB.id);
  state = closeTab(state, BROWSER_TAB.id);
  assert.equal(state.activeId, "file:a");
  state = openTab(state, BROWSER_TAB);
  assert.deepEqual(state.tabs.map((t) => t.id), ["file:a", "terminal:", "browser:"]);
});

test("whole names win over extensions", () => {
  const kinds = {
    "docker-compose.yml": "docker", Dockerfile: "docker", ".dockerignore": "docker",
    ".env.local": "env", ".gitignore": "git", "App.TSX": "typescript", "a.mjs": "javascript",
    "ci.yaml": "config", LICENSE: "document", "x.constructor": "document",
    "shot.PNG": "image", "clip.mp4": "video", "screen.mov": "video", "demo.webm": "video",
  };
  for (const [name, kind] of Object.entries(kinds)) assert.equal(fileKind(name), kind, name);
});

test("mediaPreview detects images and videos while leaving text and svg to the editor", () => {
  assert.deepEqual(mediaPreview("shot.PNG"), { kind: "image", mime: "image/png" });
  assert.deepEqual(mediaPreview("clip.mp4"), { kind: "video", mime: "video/mp4" });
  assert.deepEqual(mediaPreview("screen.mov"), { kind: "video", mime: "video/quicktime" });
  assert.deepEqual(mediaPreview("demo.webm"), { kind: "video", mime: "video/webm" });
  assert.deepEqual(mediaPreview("movie.mkv"), { kind: "video", mime: "video/x-matroska" });
  assert.equal(mediaPreview("icon.svg"), null);
  assert.equal(mediaPreview("README.md"), null);
});

test("diff lines are numbered as in the old and the new file", () => {
  const runs = diffRuns(
    ["diff --git a/a b/a", "@@ -9,3 +9,3 @@", " x", "-y", "+z", "\\ No newline at end of file", " w"].join("\n"),
  );
  assert.deepEqual(diffGutters(runs).flatMap((g) => g.split("\n")), [
    "     ", "     ", " 9  9", "10   ", "   10", "     ", "11 11",
  ]);
});

test("a mentioned path is set apart from the text around the cursor", () => {
  assert.deepEqual(insertMention("", 0, "a.ts"), { text: "@a.ts ", cursor: 6 });
  assert.deepEqual(insertMention("see", 3, "a.ts"), { text: "see @a.ts ", cursor: 10 });
  assert.deepEqual(insertMention("see  now", 4, "a.ts"), { text: "see @a.ts now", cursor: 10 });
});
