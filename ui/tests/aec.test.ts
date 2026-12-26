import assert from "node:assert/strict";
import { test } from "node:test";
import { createEchoCanceller, createPlaybackReference, loadAec3 } from "../src/aec.ts";
import { createAutoGain, rms } from "../src/liveAudio.ts";

const PLAY = 24_000;
const MIC = 48_000;
const OUT = 16_000;
const aec3 = await loadAec3();

/** The same numbers in every run. */
function random(seed: number) {
  return () => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 2 ** 32;
  };
}

/** Syllables of a gliding voice and of hiss, with pauses, at an RMS of about `loudness`. */
function speech(seconds: number, rate: number, pitch: number, seed: number, loudness = 0.1) {
  const next = random(seed);
  const out = new Float32Array(Math.round(seconds * rate));
  for (let at = 0; at < out.length; ) {
    const length = Math.round((0.12 + 0.18 * next()) * rate);
    const voiced = next() < 0.75;
    const base = pitch * (0.85 + 0.4 * next());
    const formants = [300 + 500 * next(), 900 + 1400 * next(), 2400 + 900 * next()];
    const tones = Array.from({ length: Math.floor(6_000 / base) }, (_, h) => {
      const hz = base * (h + 1);
      const amp = formants.reduce((sum, f, i) => sum + Math.exp(-(((hz - f) / 180) ** 2)) / (i + 1), 0.02);
      return { step: (2 * Math.PI * hz) / rate, amp, phase: 2 * Math.PI * next() };
    });
    for (let i = 0; i < length && at + i < out.length; i++) {
      const envelope = Math.sin((Math.PI * i) / length) ** 0.7;
      let v = voiced ? 0 : 0.8 * (next() - 0.5);
      if (voiced) for (const { step, amp, phase } of tones) v += amp * Math.sin(step * i * (1 + (0.05 * i) / length) + phase);
      out[at + i] = v * envelope;
    }
    at += length + Math.round((next() < 0.15 ? 0.3 : 0.03) * rate);
  }
  const scale = loudness / rms(out);
  return out.map((v) => Math.max(-1, Math.min(1, v * scale)));
}

/** A direct sound and what the room reflects for 120 ms, with the energy of `gain`. */
function room(gain: number, seed = 7) {
  const next = random(seed);
  const taps = [{ at: 0, amp: 1 }];
  for (let i = 0; i < 40; i++) {
    const ms = 2 + 118 * next();
    taps.push({ at: Math.round((ms / 1000) * PLAY), amp: (next() < 0.5 ? -0.4 : 0.4) * Math.exp(-ms / 30) });
  }
  const scale = gain / Math.sqrt(taps.reduce((sum, { amp }) => sum + amp * amp, 0));
  return taps.map(({ at, amp }) => ({ at, amp: amp * scale }));
}

interface Scene {
  seconds: number;
  /** Heard by the microphone, at MIC; `far` is what the speaker plays, at PLAY. */
  near?: Float32Array;
  far: Float32Array;
  delayMs: number | ((second: number) => number);
  gain?: number;
  /** The speaker's clock runs faster by this much. */
  driftPpm?: number;
  /** What the microphone makes of a sample. */
  distort?: (sample: number, second: number) => number;
  /** Told to the reference instead of `far`. */
  schedule?: (reference: ReturnType<typeof createPlaybackReference>) => void;
  /** Called before each block. */
  during?: (second: number, reference: ReturnType<typeof createPlaybackReference>) => void;
}

/** A call as useLiveVoice makes it: blocks of 2048 samples and two clocks that are read inexactly. */
function call({ seconds, near, far, delayMs, gain = 0.1, driftPpm = 0, distort, schedule, during }: Scene) {
  const START = 1.37;
  const next = random(3);
  const reference = createPlaybackReference(PLAY, 1);
  if (schedule) schedule(reference);
  else {
    // Like the pieces of an answer.
    for (let i = 0; i < far.length; i += 960) reference.add(far.subarray(i, i + 960), PLAY, START + i / PLAY);
  }
  const taps = room(gain);
  const mic = Float32Array.from({ length: seconds * MIC }, (_, i) => {
    const second = i / MIC;
    const at = (second * (1 + driftPpm * 1e-6) - (typeof delayMs === "number" ? delayMs : delayMs(second)) / 1000) * PLAY;
    const whole = Math.floor(at);
    let v = 6e-4 * (next() - 0.5) + (near?.[i] ?? 0);
    for (const tap of taps) {
      const from = far[whole - tap.at] ?? 0;
      v += tap.amp * (from + ((far[whole - tap.at + 1] ?? 0) - from) * (at - whole));
    }
    return distort ? distort(v, second) : v;
  });
  const canceller = createEchoCanceller(aec3, reference, { mic: MIC, played: PLAY, out: OUT });
  const out = new Float32Array(seconds * OUT);
  let length = 0;
  let spent = 0;
  for (let i = 0; i + 2048 <= mic.length; i += 2048) {
    during?.(i / MIC, reference);
    const jitter = 0.006 * (next() - 0.5);
    const began = performance.now();
    const heard = canceller.process(mic.slice(i, i + 2048), i, START + (i / MIC) * driftPpm * 1e-6 + jitter);
    spent += performance.now() - began;
    out.set(heard, length);
    length += heard.length;
  }
  canceller.dispose();
  return { mic, out: out.subarray(0, length), load: spent / (seconds * 1000) };
}

const between = (samples: Float32Array, rate: number, from: number, to: number) =>
  samples.subarray(Math.round(from * rate), Math.round(to * rate));
const db = (ratio: number) => 20 * Math.log10(ratio);
/** Echo return loss enhancement: by how much the microphone got quieter. */
const erle = (r: { mic: Float32Array; out: Float32Array }, from: number, to: number) =>
  db(rms(between(r.mic, MIC, from, to)) / rms(between(r.out, OUT, from, to)));

/** How much of `wanted` (at MIC) is in `out`, wherever within 40 ms it is. */
function likeness(out: Float32Array, wanted: Float32Array, from: number, to: number) {
  const b = between(wanted, MIC, from, to);
  let best = 0;
  for (let lag = 0; lag < 0.04 * OUT; lag++) {
    let ab = 0;
    let aa = 0;
    let bb = 0;
    for (let i = 0; i < b.length / 3; i++) {
      const x = out[Math.round(from * OUT) + i + lag] ?? 0;
      const y = b[3 * i]!;
      ab += x * y;
      aa += x * x;
      bb += y * y;
    }
    best = Math.max(best, ab / Math.sqrt(aa * bb));
  }
  return best;
}

const far = speech(12, PLAY, 210, 1);

for (const delayMs of [50, 150, 300]) {
  test(`the echo of a room is removed when it comes ${delayMs} ms late`, (t) => {
    const result = call({ seconds: 12, far, delayMs });
    const first = erle(result, 0.3, 2);
    const later = erle(result, 4, 12);
    t.diagnostic(`ERLE ${first.toFixed(1)} dB at first, ${later.toFixed(1)} dB later; ${(result.load * 100).toFixed(1)}% of a core`);
    assert.ok(first > 10, `at first: ${first}`);
    assert.ok(later > 20, `later: ${later}`);
  });
}

test("clocks that drift apart and a delay that changes do not bring the echo back", (t) => {
  const drift = erle(call({ seconds: 12, far, delayMs: 120, driftPpm: 100 }), 4, 12);
  const moved = erle(call({ seconds: 12, far, delayMs: (s) => (s < 5 ? 100 : 145) }), 7, 12);
  t.diagnostic(`ERLE ${drift.toFixed(1)} dB with 100 ppm of drift, ${moved.toFixed(1)} dB after the delay grew by 45 ms`);
  assert.ok(drift > 18, `drift: ${drift}`);
  assert.ok(moved > 18, `moved: ${moved}`);
});

test("the user is heard while the AI speaks", (t) => {
  const near = new Float32Array(12 * MIC);
  near.set(speech(4, MIC, 120, 9, 0.015), 7 * MIC);
  const result = call({ seconds: 12, far, near, delayMs: 120 });
  const kept = db(rms(between(result.out, OUT, 7, 11)) / rms(between(near, MIC, 7, 11)));
  const before = likeness(Float32Array.from({ length: 12 * OUT }, (_, i) => result.mic[3 * i]!), near, 7, 11);
  const after = likeness(result.out, near, 7, 11);
  t.diagnostic(`level ${kept.toFixed(1)} dB, correlation with the user ${before.toFixed(2)} -> ${after.toFixed(2)}`);
  assert.ok(kept > -6 && kept < 2, `level: ${kept}`);
  assert.ok(after > 0.75 && after > before, `likeness: ${before} -> ${after}`);
});

test("the gain of a quiet microphone does not bring the echo back", (t) => {
  // The user speaks, which turns the gain up, before the AI does.
  const near = new Float32Array(12 * MIC);
  near.set(speech(2, MIC, 120, 9, 0.006), MIC);
  const played = far.slice().fill(0, 0, 4 * PLAY);
  const { mic, out } = call({ seconds: 12, far: played, near, delayMs: 120 });
  const amplified = (samples: Float32Array, rate: number) => {
    const agc = createAutoGain(rate);
    const block = Math.round(0.04 * rate);
    for (let i = 0; i < samples.length; i += block) agc(samples.subarray(i, i + block));
    return rms(between(samples, rate, 4.2, 12));
  };
  const without = amplified(mic, MIC);
  const left = amplified(out, OUT);
  t.diagnostic(`echo after the gain: RMS ${without.toFixed(4)} without AEC, ${left.toFixed(4)} with it`);
  assert.ok(without > 0.05 && left < 0.004, `${without} -> ${left}`);
});

test("the user is left alone when the speaker is not heard, as with headphones", (t) => {
  const near = speech(20, MIC, 120, 9, 0.015);
  const result = call({ seconds: 20, far: speech(20, PLAY, 210, 1), near, delayMs: 50, gain: 0 });
  // AEC3 takes a while to be sure of it.
  const kept = db(rms(between(result.out, OUT, 12, 20)) / rms(between(near, MIC, 12, 20)));
  t.diagnostic(`level ${kept.toFixed(1)} dB`);
  assert.ok(kept > -3 && kept < 1, `level: ${kept}`);
});

test("muting, or a DC offset of the microphone, does not make it forget the echo", (t) => {
  const muted = call({ seconds: 12, far, delayMs: 120, distort: (v, second) => (second > 5 && second < 8 ? 0 : v) });
  assert.equal(rms(between(muted.out, OUT, 5.6, 7.9)), 0);
  const after = erle(muted, 8.2, 12);
  const { mic, out } = call({ seconds: 12, far, delayMs: 120, distort: (v) => v + 0.02 });
  const offset = db(rms(between(mic, MIC, 4, 12).map((v) => v - 0.02)) / rms(between(out, OUT, 4, 12)));
  t.diagnostic(`ERLE ${after.toFixed(1)} dB after muting, ${offset.toFixed(1)} dB with a DC offset`);
  assert.ok(after > 18, `after muting: ${after}`);
  assert.ok(offset > 18, `with an offset: ${offset}`);
});

test("a microphone that is silent between words is not taken for muted", (t) => {
  // A noise gate: complete silence, except where the echo is loud.
  let open = 0;
  const distort = (v: number, second: number) => {
    if (Math.abs(v) > 0.004) open = second + 0.02;
    return second < open ? v : 0;
  };
  const gated = erle(call({ seconds: 12, far, delayMs: 120, distort }), 4, 12);
  t.diagnostic(`ERLE ${gated.toFixed(1)} dB`);
  assert.ok(gated > 18, `gated: ${gated}`);
});

test("the reference is what was really played", () => {
  const reference = createPlaybackReference(1_000, 1);
  const read = (from: number, length = 4) => {
    const out = new Float32Array(length);
    reference.read(from, out);
    return [...out];
  };
  // One right after the other, the second at half the rate.
  reference.add(Float32Array.of(0.25, 0.5), 1_000, 1);
  reference.add(Float32Array.of(0.5, 1), 500, 1.002);
  assert.deepEqual(read(998), [0, 0, 0.25, 0.5]);
  assert.deepEqual(read(1_002), [0.5, 0.75, 1, 0.5]);
  assert.deepEqual(read(1_006), [0, 0, 0, 0]);

  // The volume counts from when it was changed, and the speaker clips.
  reference.add(new Float32Array(100).fill(0.75), 1_000, 1.1);
  reference.setVolume(0.5, 1.102);
  reference.setVolume(2, 1.103);
  assert.deepEqual(read(1_100), [0.75, 0.75, 0.375, 1]);

  // Barge-in: what was still to come is never heard, but the next answer is.
  reference.add(new Float32Array(100).fill(0.5), 1_000, 1.2);
  reference.setVolume(1, 1.15);
  reference.cut(1.152);
  assert.deepEqual(read(1_150), [0.75, 0.75, 0, 0]);
  assert.ok(read(1_200, 100).every((v) => v === 0));
  reference.add(Float32Array.of(0.25), 1_000, 1.21);
  assert.deepEqual(read(1_209), [0, 0.25, 0, 0]);
  reference.clear();
  assert.deepEqual(read(1_209), [0, 0, 0, 0]);
});

test("after an interruption the user is heard and the next answer is cancelled", (t) => {
  const START = 1.37;
  const played = far.slice();
  // Interrupted at 5 s, answered again at 8 s.
  played.fill(0, 5 * PLAY, 8 * PLAY);
  const near = new Float32Array(12 * MIC);
  near.set(speech(2, MIC, 120, 9, 0.015), 5.5 * MIC);
  let stopped = false;
  let resumed = false;
  const result = call({
    seconds: 12,
    far: played,
    near,
    delayMs: 120,
    schedule: (reference) => reference.add(far, PLAY, START),
    during: (second, reference) => {
      if (!stopped && second >= 4.9) {
        stopped = true;
        reference.cut(START + 5);
      }
      if (!resumed && second >= 7.8) {
        resumed = true;
        reference.add(far.subarray(8 * PLAY), PLAY, START + 8);
      }
    },
  });
  const kept = db(rms(between(result.out, OUT, 5.5, 7.5)) / rms(between(near, MIC, 5.5, 7.5)));
  const next = erle(result, 8.2, 12);
  t.diagnostic(`user ${kept.toFixed(1)} dB, ERLE of the next answer ${next.toFixed(1)} dB`);
  assert.ok(kept > -2 && kept < 1, `level: ${kept}`);
  assert.ok(next > 18, `next answer: ${next}`);
});

test("silence, clipping, volume changes and jumping clocks leave it stable", () => {
  const reference = createPlaybackReference(PLAY, 1);
  reference.add(far, PLAY, 0);
  const canceller = createEchoCanceller(aec3, reference, { mic: 44_100, played: PLAY, out: OUT });
  const agc = createAutoGain(OUT);
  const next = random(5);
  let frame = 0;
  for (let i = 0; i < 240; i++) {
    const phase = Math.floor(i / 40);
    if (i % 10 === 0) reference.setVolume([0, 2, 0.3, 1][(i / 10) % 4]!, i * 0.046);
    const block = Float32Array.from({ length: 2048 }, () =>
      phase % 3 === 0 ? 0 : phase % 3 === 1 ? Math.sign(next() - 0.5) : 0.2 * (next() - 0.5),
    );
    // Samples get lost, and one of the clocks stands still for a while.
    if (i % 50 === 49) frame += 5_000;
    const samples = canceller.process(block, frame, i > 100 && i < 130 ? -i * 0.046 : 0.01 * next());
    frame += block.length;
    agc(samples);
    assert.ok(samples.length > 0 && samples.every((v) => Math.abs(v) <= 1), `block ${i}`);
  }
  canceller.dispose();
});

test("many calls fit into the memory of one module", () => {
  for (let i = 0; i < 40; i++) {
    const reference = createPlaybackReference(PLAY, 1);
    const canceller = createEchoCanceller(aec3, reference, { mic: MIC, played: PLAY, out: OUT });
    assert.equal(canceller.process(new Float32Array(960), 0, 0).length, 320);
    canceller.dispose();
  }
});
