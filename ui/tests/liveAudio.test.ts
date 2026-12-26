import assert from "node:assert/strict";
import { test } from "node:test";
import {
  decodeFile,
  decodePcm,
  encodePcm,
  inOrder,
  micConstraints,
  mixChannels,
  pcmChunker,
  toolText,
  trackTools,
} from "../src/liveAudio.ts";

/** Everything the chunker makes of `seconds` of a tone, fed in blocks like the browser does. */
function resample(rate: number, hz: number, seconds: number) {
  const chunks: Int16Array[] = [];
  const push = pcmChunker(rate, 16_000, 1_600, (pcm) => chunks.push(pcm));
  const all = Float32Array.from({ length: rate * seconds }, (_, i) => 0.5 * Math.sin((2 * Math.PI * hz * i) / rate));
  for (let i = 0; i < all.length; i += 2048) push(all.subarray(i, i + 2048));
  return chunks;
}

test("the microphone becomes 100 ms chunks at 16 kHz, whatever its rate", () => {
  for (const rate of [8_000, 16_000, 24_000, 44_100, 48_000]) {
    const chunks = resample(rate, 200, 2);
    // The last one may still wait for a sample.
    assert.ok(chunks.length === 20 || chunks.length === 19, `${rate}: ${chunks.length}`);
    assert.ok(chunks.every((c) => c.length === 1_600));
    const samples = chunks.flatMap((c) => [...c]);
    const peak = Math.max(...samples);
    assert.ok(Math.abs(peak - 0x7fff / 2) < 400, `${rate}: ${peak}`);
    // The pitch stays: a 200 Hz tone rises through zero 200 times a second.
    const rises = samples.filter((v, i) => i > 0 && samples[i - 1]! < 0 && v >= 0).length;
    assert.ok(Math.abs(rises / (samples.length / 16_000) - 200) < 3, `${rate}: ${rises}`);
  }
});

test("too loud samples are clipped instead of wrapping around", () => {
  let pcm = new Int16Array();
  pcmChunker(16_000, 16_000, 2, (chunk) => (pcm = chunk))(Float32Array.of(3, -3));
  assert.deepEqual([...pcm], [0x7fff, -0x7fff]);
});

test("PCM survives the way through base64", () => {
  const samples = decodePcm(encodePcm(Int16Array.of(0, 16384, -16384, 32767, -32768)));
  assert.deepEqual([...samples], [0, 0.5, -0.5, 32767 / 32768, -1]);
});

test("the tool that started last is shown until every one is done", () => {
  let running = trackTools([], "kame_ask_node", false);
  assert.equal(toolText(running), "⚡ 서버에 요청 중…");
  running = trackTools(running, "kame_spawn_worker", false);
  assert.equal(toolText(running), "⚡ 워커 시작 중… (2)");
  running = trackTools(running, "kame_spawn_worker", true);
  assert.equal(toolText(running), "⚡ 서버에 요청 중…");
  running = trackTools(running, "kame_ask_node", true);
  assert.equal(toolText(running), "");
  assert.deepEqual(trackTools([], "unknown", true), []);
});

test("audio files are used in the order they came, unless forgotten", async () => {
  const used: string[] = [];
  const queue = inOrder<string>((v) => used.push(v));
  const later = (value: string, ms: number) => () => new Promise<string>((done) => setTimeout(done, ms, value));
  const settled = () => new Promise((done) => setTimeout(done, 60));
  queue.push(later("a", 20));
  queue.push(() => Promise.reject(new Error("not audio")));
  queue.push(() => {
    throw new Error("closed");
  });
  queue.push(later("b", 1));
  await settled();
  assert.deepEqual(used, ["a", "b"]);

  queue.push(later("old", 20));
  queue.push(later("older still", 1));
  queue.reset();
  // It does not wait for what was forgotten.
  queue.push(later("new", 1));
  await settled();
  assert.deepEqual(used, ["a", "b", "new"]);

  assert.deepEqual([...new Uint8Array(decodeFile("AQL/"))], [1, 2, 255]);
});

test("call mode turns all microphone processing on or off together", () => {
  assert.deepEqual(micConstraints("", false), {
    echoCancellation: false,
    noiseSuppression: false,
    autoGainControl: false,
  });
  assert.deepEqual(micConstraints("usb", true), {
    echoCancellation: true,
    noiseSuppression: true,
    autoGainControl: true,
    deviceId: { ideal: "usb" },
  });
});

test("the channels of a microphone are averaged into one", () => {
  const mono = Float32Array.of(0.5, -0.5);
  assert.equal(mixChannels([mono]), mono);
  assert.deepEqual([...mixChannels([Float32Array.of(1, 0.5), Float32Array.of(0, -0.5)])], [0.5, 0]);
});
