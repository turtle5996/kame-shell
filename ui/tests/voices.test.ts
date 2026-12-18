import assert from "node:assert/strict";
import { test } from "node:test";
import { isKorean, sortVoices, speechRate, toVoiceList } from "../src/voices.ts";

test("speech rate falls back to the default and stays in range", () => {
  assert.equal(speechRate(undefined), 1.25);
  assert.equal(speechRate(null), 1.25);
  assert.equal(speechRate(NaN), 1.25);
  assert.equal(speechRate(1.5), 1.5);
  assert.equal(speechRate(9), 2);
  assert.equal(speechRate(0), 0.8);
});

test("voice lists are read flat and grouped", () => {
  const flat = toVoiceList({
    voices: [{ id: "Yuna", name: "Yuna", language: "ko_KR", backend: "macos_say" }, { name: "" }, null],
    voices_dir: "/home/me/voices",
  });
  assert.deepEqual(flat, {
    voices: [{ id: "Yuna", name: "Yuna", language: "ko_KR", backend: "macos_say" }],
    voices_dir: "/home/me/voices",
  });
  const grouped = toVoiceList({ voices: { openai_api: ["alloy"], edge_tts: [{ id: "a", lang: "ko-KR" }] } });
  assert.deepEqual(grouped.voices, [
    { id: "alloy", name: "alloy", language: "", backend: "openai_api" },
    { id: "a", name: "a", language: "ko-KR", backend: "edge_tts" },
  ]);
  assert.deepEqual(toVoiceList(undefined), { voices: [], voices_dir: null });
});

test("Korean voices come first, each once", () => {
  const voice = (id: string, language: string) => ({ id, name: id, language, backend: "x" });
  const sorted = sortVoices([voice("Alex", "en-US"), voice("Yuna", "ko_KR"), voice("Kok", "kok-IN"), voice("Yuna", "ko_KR")]);
  assert.deepEqual(sorted.map((v) => v.id), ["Yuna", "Alex", "Kok"]);
  assert.ok(isKorean(voice("ko_KR-kss-medium", "")));
  assert.ok(!isKorean(voice("Alex", "")));
});
