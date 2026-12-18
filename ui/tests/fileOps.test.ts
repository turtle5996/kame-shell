import assert from "node:assert/strict";
import { after, test } from "node:test";
import { createServer } from "vite";
import type { FileEntry, Project } from "../src/types.ts";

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

const { childPath, entryNameProblem, isPage, movedPath, parentOf, renamedPath } = await vite.ssrLoadModule(
  "/src/components/FilePanel.tsx",
);
const { api } = await vite.ssrLoadModule("/src/api.ts");

const project = { id: "p", node_id: "n" } as Project;
const entry = (path: string): FileEntry => ({ name: path.split("/").pop()!, path, is_dir: false, size: 0 });

test("a new entry next to a file goes into the folder of that file", () => {
  assert.equal(parentOf("src/components/App.tsx"), "src/components");
  assert.equal(parentOf("README.md"), "");
  assert.equal(parentOf(""), "");
  assert.equal(childPath("", "a.ts"), "a.ts");
  assert.equal(childPath("src/components", "a.ts"), "src/components/a.ts");
});

test("renaming changes only the last part of the path", () => {
  assert.equal(renamedPath("README.md", "읽어보기.md"), "읽어보기.md");
  assert.equal(renamedPath("src/src/src", "lib"), "src/src/lib");
});

test("what is inside a renamed folder moves along", () => {
  assert.equal(movedPath("src/a/b.ts", "src/a", "src/z"), "src/z/b.ts");
  assert.equal(movedPath("src/a", "src/a", "src/z"), "src/z");
  assert.equal(movedPath("src/ab/c.ts", "src/a", "src/z"), "src/ab/c.ts");
});

test("names that would replace another entry or leave the folder are refused", () => {
  const siblings = [entry("src/App.tsx"), entry("src/한글.md")];
  assert.equal(entryNameProblem("new.ts", siblings), "");
  assert.match(entryNameProblem("app.tsx", siblings), /이미 있습니다/);
  // macOS may list the letters of a Korean name in parts.
  assert.match(entryNameProblem("한글.md".normalize("NFD"), siblings), /이미 있습니다/);
  // Its own name in another case is free.
  assert.equal(entryNameProblem("app.tsx", siblings, "src/App.tsx"), "");
  for (const name of ["", ".", "..", "../a", "a/b", "a\\b"]) assert.notEqual(entryNameProblem(name, []), "", name);
});

test("only pages are offered to the browser", () => {
  for (const name of ["index.html", "A.HTM", "logo.svg"]) assert.equal(isPage(name), true, name);
  for (const name of ["html", "index.html.bak", "a.ts"]) assert.equal(isPage(name), false, name);
});

test("requests follow the server's contract", async (t) => {
  const calls: unknown[][] = [];
  let answer = () => new Response('{"path":"x"}');
  t.mock.method(globalThis, "fetch", async (url: string, init: RequestInit) => {
    const { pathname, searchParams } = new URL(url);
    const body = init.body ? JSON.parse(init.body as string) : undefined;
    calls.push([init.method, pathname.replace("/api/v1", ""), Object.fromEntries(searchParams), body]);
    return answer();
  });
  assert.deepEqual(await api.mkdir(project, "src/new"), { path: "x" });
  await api.mkdir(project, "src/new", "w");
  await api.renameFile(project, "a.ts", "b.ts");
  await api.renameFile(project, "a.ts", "b.ts", "w");
  await api.duplicateFile(project, "a.ts", null);
  await api.duplicateFile(project, "a.ts", "w");
  await api.writeFile(project, "빈 파일.ts", "", "w");
  answer = () => new Response(null, { status: 204 });
  assert.equal(await api.deleteFile(project, "a & b.ts"), undefined);
  await api.deleteFile(project, "a.ts", "w");
  const main = { project_id: "p" };
  const branch = { project_id: "p", worktree_id: "w" };
  assert.deepEqual(calls, [
    ["POST", "/nodes/n/files/mkdir", {}, { ...main, path: "src/new" }],
    ["POST", "/nodes/n/files/mkdir", {}, { ...branch, path: "src/new" }],
    ["POST", "/nodes/n/files/rename", {}, { ...main, from: "a.ts", to: "b.ts" }],
    ["POST", "/nodes/n/files/rename", {}, { ...branch, from: "a.ts", to: "b.ts" }],
    ["POST", "/nodes/n/files/duplicate", {}, { ...main, path: "a.ts" }],
    ["POST", "/nodes/n/files/duplicate", {}, { ...branch, path: "a.ts" }],
    ["PUT", "/nodes/n/files/content", { ...branch, path: "빈 파일.ts" }, { content: "" }],
    ["DELETE", "/nodes/n/files", { ...main, path: "a & b.ts" }, undefined],
    ["DELETE", "/nodes/n/files", { ...branch, path: "a.ts" }, undefined],
  ]);
});

test("a refused change is told with the reason of the server", async (t) => {
  t.mock.method(globalThis, "fetch", async () => new Response('{"error":"already exists"}', { status: 409 }));
  await assert.rejects(api.renameFile(project, "a", "b"), { message: "already exists" });
});
