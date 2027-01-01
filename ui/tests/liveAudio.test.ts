import assert from "node:assert/strict";
import { test } from "node:test";
import {
  createAutoGain,
  decodeFile,
  decodePcm,
  encodePcm,
  inOrder,
  micConstraints,
  musicDucker,
  mixChannels,
  pcmChunker,
  rms,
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

test("call mode microphone processing is always enabled", () => {
  assert.deepEqual(micConstraints(""), {
    echoCancellation: true,
    noiseSuppression: true,
    autoGainControl: true,
  });
  assert.deepEqual(micConstraints("usb"), {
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

test("auto gain boosts quiet speech without pumping silence or clipping peaks", () => {
  const agc = createAutoGain(48_000);
  // Silence stays below the noise floor and is not boosted.
  const quietNoise = new Float32Array(2048).fill(0.0005);
  agc(quietNoise);
  assert.ok(rms(quietNoise) < 0.001, `noise boosted: ${rms(quietNoise)}`);

  // Quiet speech (like MATA C10 without OS AGC, ~0.0054 RMS) ramps up to speech level.
  let block = new Float32Array(128);
  for (let i = 0; i < 400; i++) {
    block = Float32Array.from({ length: 128 }, (_, j) => 0.008 * Math.sin((2 * Math.PI * 220 * (i * 128 + j)) / 48_000));
    agc(block);
  }
  const boosted = rms(block);
  assert.ok(boosted > 0.07 && boosted < 0.14, `quiet speech rms: ${boosted}`);

  // Sudden loud transient is capped below clipping.
  const loud = new Float32Array(128).fill(0.8);
  agc(loud);
  assert.ok(Math.max(...loud) <= 0.9501, `peak clipped: ${Math.max(...loud)}`);
});

test("music ducks through speech pauses and adapts to steady background sound", () => {
  const duck = musicDucker();
  assert.equal(duck(0.004, 0), false);
  assert.equal(duck(0.04, 0.05), true);
  assert.equal(duck(0, 0.55), true);
  assert.equal(duck(0, 0.8), false);
  for (let i = 20; i < 140; i++) duck(0.02, i / 20);
  assert.equal(duck(0.02, 7), false);
  assert.equal(duck(0.08, 7.05), true);
});

test("smart ducking ignores humming, quiet noise and brief bursts, then holds through speech pauses", () => {
  for (const rate of [16_000, 44_100, 48_000]) {
    const duck = musicDucker("smart");
    const tone = (hz: number, gain: number) =>
      Float32Array.from({ length: rate / 50 }, (_, i) => gain * Math.sin(2 * Math.PI * hz * i / rate));
    const hum = tone(250, 0.055);
    const noise = tone(3600, 0.004);
    const speech = tone(240, 0.09);
    const consonants = tone(3500, 0.06);
    for (let i = 0; i < speech.length; i++) speech[i]! += consonants[i]!;
    let now = 0;
    const hear = (samples: Float32Array) => duck(rms(samples), now += 0.02, samples, rate);
    for (let i = 0; i < 60; i++) assert.equal(hear(hum), false);
    for (let i = 0; i < 5; i++) assert.equal(hear(speech), false);
    for (let i = 0; i < 30; i++) assert.equal(hear(noise), false);
    for (let i = 0; i < 5; i++) assert.equal(hear(speech), false);
    assert.equal(hear(noise), false);
    for (let i = 0; i < 8; i++) assert.equal(hear(speech), false);
    assert.equal(hear(speech), true);
    assert.equal(duck(0, now + 0.6, noise, rate), true);
    assert.equal(duck(0, now + 0.7, noise, rate), false);
  }
});

test("AI-only ignores the microphone and off ignores both sources", () => {
  const mic = Float32Array.from({ length: 2048 }, (_, i) => i % 2 ? 0.1 : -0.1);
  for (const mode of ["ai_only", "off"] as const) {
    const duck = musicDucker(mode);
    for (let i = 0; i < 20; i++) assert.equal(duck(0.1, i / 20, mic, 48000), false);
    assert.equal(duck(0, 1, mic, 48000, true), mode === "ai_only");
    assert.equal(duck(0, 1.1, mic, 48000, false), false);
  }
});
