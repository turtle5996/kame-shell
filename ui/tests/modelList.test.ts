import assert from "node:assert/strict";
import { test } from "node:test";
import { baseModel, modelEntries, modelLabel } from "../src/modelList.ts";

test("antigravity lists each model once, as the effort bar picks the effort", () => {
  const listed = ["gemini-4-neon-high", "gemini-4-neon-xhigh", "gemini-4-carbon-low", "gemini-pro-orchestrator"];
  const ids = modelEntries("agy-cli", listed).map((e) => e.id);
  assert.deepEqual(ids, ["gemini-4-neon", "gemini-4-carbon", "gemini-pro-orchestrator"]);
  assert.equal(baseModel("claude-cli", "x-high"), "x-high");
});

test("claude models get names, lose aliases and fold older generations", () => {
  const listed = ["claude-opus-5-5", "claude-sonnet-5-5", "claude-sonnet-4-6", "claude-haiku-4-5", "opus", "claude-haiku-5-5"];
  const entries = modelEntries("claude-cli", listed);
  assert.deepEqual(
    entries.map((e) => [e.label, e.older]),
    [["Opus 5.5", false], ["Sonnet 5.5", false], ["Haiku 5.5", false], ["Sonnet 4.6", true], ["Haiku 4.5", true]],
  );
  assert.equal(modelLabel("claude-opus-5-5").hint, "가장 똑똑함, 복잡한 작업용");
  assert.equal(modelLabel("gpt-5.4").label, "gpt-5.4");
});

test("claude fable, patchless, and dated model IDs format and fold properly", () => {
  const listed = [
    "claude-opus-5-6",
    "claude-fable-5-2",
    "claude-opus-5",
    "claude-fable-5-1",
    "claude-haiku-4-5-20251001",
    "claude-haiku-5-5",
  ];
  const entries = modelEntries("claude-cli", listed);
  assert.deepEqual(
    entries.map((e) => [e.label, e.older]),
    [
      ["Opus 5.6", false],
      ["Fable 5.2", false],
      ["Haiku 5.5", false],
      ["Opus 5", true],
      ["Fable 5.1", true],
      ["Haiku 4.5", true],
    ],
  );
  assert.equal(modelLabel("claude-fable-5-2").hint, "가장 어려운 작업용");
});

test("Codex keeps CLI IDs and displays searchable model names", () => {
  const ids = ["gpt-6.3-astra", "gpt-6.2-sol", "gpt-6.1-sol"];
  const entries = modelEntries("codex-cli", ids);
  assert.deepEqual(entries.map((e) => e.id), ids);
  assert.deepEqual(entries.map((e) => e.label), ["Astra 6.3", "Sol 6.2", "Sol 6.1"]);
});
