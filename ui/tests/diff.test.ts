import assert from "node:assert/strict";
import { test } from "node:test";
import { diffRuns } from "../src/diff.ts";

test("headers, hunks and changes are told apart, also when a change looks like a header", () => {
  const diff = [
    "diff --git a/q.sql b/q.sql",
    "--- a/q.sql",
    "+++ b/q.sql",
    "@@ -1,2 +1,2 @@",
    " select 1;",
    "--- old comment",
    "+++ new",
    "+more",
    "diff --git a/b b/b",
    "--- a/b",
    "",
  ].join("\n");
  assert.deepEqual(
    diffRuns(diff).map((run) => [run.kind, run.lines.length]),
    [["meta", 3], ["hunk", 1], ["context", 1], ["remove", 1], ["add", 2], ["meta", 2]],
  );
});
