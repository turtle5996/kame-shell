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

test("live voices are listed briefly, by language, gender and number", async () => {
  const { groupLiveVoices, liveVoiceLabel } = await import("../src/voices.ts");
  const voice = (name: string, gender: string | null, description: string | null, language?: string | null) => ({
    id: name,
    name,
    language,
    gender,
    description,
  });
  const ten = voice("Digital Assistant 10", "male", "33-year-old Parent from Seoul, South Korea. Speaks Seoul Korean. Voice is witty.");
  const two = voice("Digital Assistant 2", "MALE", "34-year-old Sibling from Busan, South Korea. Speaks Busan Korean. Voice is soothing.");
  const bare = voice("Bare", null, null);
  const yuki = voice("Yuki", "female", "24-year-old Student from Osaka, Japan. Speaks Kansai Japanese.", "ja-JP");
  const ren = voice("Ren", "male", "28-year-old Engineer from Tokyo, Japan. Speaks Tokyo Japanese.", "ja-JP");
  const forty = voice("Forty", "female", "40-year-old Narrator from Seoul, South Korea. Speaks Seoul Korean.", "ko-KR");
  const fifty = voice("Fifty", "male", "52-year-old Host from Tokyo, Japan. Speaks Tokyo Japanese.", "ja-JP");
  assert.equal(liveVoiceLabel(ten), "Digital Assistant 10 · 33세");
  assert.equal(liveVoiceLabel(two), "Digital Assistant 2 · 34세 · 부산 말씨");
  assert.equal(liveVoiceLabel(bare), "Bare");
  assert.equal(liveVoiceLabel(yuki), "Yuki · 24세 · 간사이 말씨");
  assert.equal(liveVoiceLabel(ren), "Ren · 28세");
  assert.deepEqual(groupLiveVoices([ten, bare, yuki, two, ren, forty, fifty]), [
    ["한국어 · 남성", [two, ten]],
    ["한국어 · 기타", [bare]],
    ["일본어 · 여성", [yuki]],
    ["일본어 · 남성", [ren]],
  ]);
});

test("only the newer Gemini Live models have the voice library", async () => {
  const { hasVoiceLibrary } = await import("../src/voices.ts");
  for (const model of ["gemini-live-1", "models/gemini-live-1", "gemini-4-live"]) assert.ok(hasVoiceLibrary(model), model);
  for (const model of ["", null, "models/gemini-2.5-flash-native-audio-preview-12-2025", "gemini-3.8-live"])
    assert.ok(!hasVoiceLibrary(model), String(model));
});
