import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import { test } from "node:test";
import type { Project, Worktree } from "../src/types.ts";

// The sources leave out the extension of what they import, as Vite allows.
registerHooks({
  resolve: (specifier, context, next) =>
    next(/^\.\.?\/\w+$/.test(specifier) ? `${specifier}.ts` : specifier, context),
});
const { branchError, childWorktrees, inWorkspace, mainWorktree, workspaceKey } = await import("../src/useWorktrees.ts");
const { api } = await import("../src/api.ts");

const project: Project = {
  id: "p",
  node_id: "n",
  name: "kame",
  root_path: "/code/kame",
  kind: "git",
  default_branch: "main",
};
const worktree = (id: string, path: string, project_id = "p"): Worktree => ({
  id,
  project_id,
  branch: id,
  path,
  status: "active",
  created_at: "2026-01-01T00:00:00Z",
});

test("the main checkout is not listed below its project", () => {
  const all = [
    worktree("main", "/code/kame"),
    worktree("feat-login", "/code/kame/.kame-worktrees/feat-login"),
    worktree("other", "/code/other/.kame-worktrees/other", "q"),
  ];
  assert.deepEqual(childWorktrees(project, all).map((w) => w.id), ["feat-login"]);
  assert.deepEqual(childWorktrees({ ...project, root_path: "/code/kame/" }, all).map((w) => w.id), ["feat-login"]);
  assert.deepEqual(childWorktrees({ ...project, kind: "folder" }, all), []);
  assert.deepEqual(childWorktrees(project, undefined), []);
  const windows = { ...project, root_path: "C:\\code\\kame" };
  assert.deepEqual(childWorktrees(windows, [worktree("main", "C:/code/kame")]), []);
});

test("mainWorktree finds the checked-out branch of the main checkout", () => {
  const all = [
    worktree("main", "/code/kame"),
    worktree("feat-login", "/code/kame/.kame-worktrees/feat-login"),
  ];
  assert.equal(mainWorktree(project, all)?.branch, "main");
  assert.equal(mainWorktree({ ...project, root_path: "/code/kame/" }, all)?.branch, "main");
  assert.equal(mainWorktree({ ...project, kind: "folder" }, all), undefined);
  assert.equal(mainWorktree(project, undefined), undefined);
  assert.equal(mainWorktree(project, [all[1]!]), undefined);
});

test("branch names follow the rules of git", () => {
  for (const name of ["feat-ui", "feat/login", "v1.2", "기능-로그인", "a@b"]) {
    assert.equal(branchError(name), "", name);
  }
  for (const name of [
    "", "a b", "-x", "/x", "x/", "a//b", "a..b", "x.", ".x", "a/.b", "x.lock", "x.lock/y",
    "a~1", "a^", "a:b", "a?", "a*", "a[b", "a\\b", "a@{b", "@", "a\x07",
  ]) {
    assert.notEqual(branchError(name), "", JSON.stringify(name));
  }
  assert.match(branchError("main", ["main"]), /이미/);
});

test("each workspace only continues its own conversations", () => {
  const main = { project_id: "p" };
  const branch = { project_id: "p", worktree_id: "w" };
  assert.ok(inWorkspace(main, "p"));
  assert.ok(inWorkspace({ ...main, worktree_id: null }, "p", null));
  assert.ok(!inWorkspace(branch, "p"));
  assert.ok(inWorkspace(branch, "p", "w"));
  assert.ok(!inWorkspace(main, "p", "w"));
  assert.ok(!inWorkspace(branch, "p", "v"));
  assert.ok(!inWorkspace(branch, "q", "w"));
  assert.ok(inWorkspace({ project_id: null }, null));
});

test("workspaces of a project have different keys", () => {
  assert.equal(workspaceKey("p"), workspaceKey("p", null));
  assert.notEqual(workspaceKey("p"), workspaceKey("p", "w"));
  assert.notEqual(workspaceKey("p", "v"), workspaceKey("p", "w"));
});

test("requests name the worktree only when there is one", async (t) => {
  const asked: { method: string; path: string; body: unknown }[] = [];
  t.mock.method(globalThis, "fetch", async (url: string, init: RequestInit) => {
    asked.push({
      method: init.method!,
      path: url.split("/api/v1")[1],
      body: init.body && JSON.parse(init.body as string),
    });
    return new Response("{}");
  });
  const last = () => asked.at(-1)!;

  await api.tree(project, "src", "w");
  assert.equal(last().path, "/nodes/n/files/tree?project_id=p&path=src&worktree_id=w");
  await api.tree(project, "src", null);
  assert.equal(last().path, "/nodes/n/files/tree?project_id=p&path=src");
  for (const ask of [
    () => api.readFile(project, "a", "w"),
    () => api.writeFile(project, "a", "", "w"),
    () => api.diff(project, "", "w"),
  ]) {
    await ask();
    assert.match(last().path, /&worktree_id=w$/);
  }

  await api.listCheckpoints("p");
  assert.equal(last().path, "/projects/p/checkpoints");
  await api.createCheckpoint("p", "x", "w");
  assert.equal(last().path, "/projects/p/checkpoints?worktree_id=w");
  await api.checkpointDiff("p", "c", "w");
  assert.equal(last().path, "/projects/p/checkpoints/c/diff?worktree_id=w");
  await api.restoreCheckpoint("p", "c", "w");
  assert.equal(last().path, "/projects/p/checkpoints/c/restore?worktree_id=w");

  await api.createSession("ai", "p", "w");
  assert.deepEqual(last().body, { ai_profile_id: "ai", project_id: "p", worktree_id: "w" });
  await api.createSession("ai", "p", null);
  assert.deepEqual(last().body, { ai_profile_id: "ai", project_id: "p" });

  await api.createWorktree("p", "feat-ui");
  assert.deepEqual(last(), { method: "POST", path: "/projects/p/worktrees", body: { branch: "feat-ui" } });
  await api.mergeWorktree("p", "w", "main");
  assert.deepEqual(last(), {
    method: "POST",
    path: "/projects/p/worktrees/w/merge",
    body: { target_branch: "main" },
  });
  await api.deleteWorktree("p", "w", true);
  assert.equal(last().method, "DELETE");
  assert.equal(last().path, "/projects/p/worktrees/w?delete_branch=1");
});
