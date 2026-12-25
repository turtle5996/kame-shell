import assert from "node:assert/strict";
import test from "node:test";
import {
  extractLive2DExpressions,
  matchLive2DExpression,
  type ExpressionEntry,
} from "../src/characterStore.ts";

test("extractLive2DExpressions extracts all expression names with file fallback and deduplication", () => {
  const model = {
    FileReferences: {
      Expressions: [
        { Name: "Blush", File: "expressions/blush.exp3.json" },
        { Name: "하트눈", File: "expressions/heart.exp3.json" },
        { File: "expressions/glasses_on.exp3.json" },
        { Name: "neutral", File: "expressions/neutral.exp3.json" },
        { Name: "blush", File: "expressions/blush2.exp3.json" },
        { Name: "  ", File: "expressions/F01.exp3.json" },
      ],
    },
  };
  assert.deepEqual(extractLive2DExpressions(model), ["Blush", "하트눈", "glasses_on", "F01"]);
  assert.deepEqual(extractLive2DExpressions(null), []);
  assert.deepEqual(extractLive2DExpressions({}), []);
});

test("matchLive2DExpression matches exact names, file bases, regex aliases, and substrings", () => {
  const entries: ExpressionEntry[] = [
    { group: "", index: 0, name: "Blush", fileBase: "exp_blush", key: "Blush exp_blush" },
    { group: "", index: 1, name: "하트눈", fileBase: "heart_eyes", key: "하트눈 heart_eyes" },
    { group: "", index: 2, name: "Smile", fileBase: "exp_01", key: "Smile exp_01" },
    { group: "", index: 3, name: "F05", fileBase: "glasses_toggle", key: "F05 glasses_toggle" },
  ];

  assert.equal(matchLive2DExpression(entries, "blush")?.index, 0);
  assert.equal(matchLive2DExpression(entries, "하트눈")?.index, 1);
  assert.equal(matchLive2DExpression(entries, "F05")?.index, 3);
  assert.equal(matchLive2DExpression(entries, "heart_eyes")?.index, 1);
  assert.equal(matchLive2DExpression(entries, "glasses_toggle")?.index, 3);
  assert.equal(matchLive2DExpression(entries, "happy", /smile|happy/i)?.index, 2);
  assert.equal(matchLive2DExpression(entries, "glasses")?.index, 3);
  assert.equal(matchLive2DExpression(entries, "neutral"), null);
  assert.equal(matchLive2DExpression(entries, "nonexistent"), null);
});
