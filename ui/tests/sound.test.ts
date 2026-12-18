import assert from "node:assert/strict";
import { test } from "node:test";
import { isSoundId, playNotificationSound, SOUNDS } from "../src/sound.ts";

let contexts = 0;
let started = 0;
let resumed = 0;
let gains: { value: number; peaks: number[] }[] = [];

class FakeAudio {
  state = "suspended";
  currentTime = 0;
  destination = {};
  constructor() {
    contexts++;
  }
  async resume() {
    resumed++;
    this.state = "running";
  }
  async suspend() {
    this.state = "suspended";
  }
  createGain() {
    const gain = {
      value: 1,
      peaks: [] as number[],
      setValueAtTime() {},
      setTargetAtTime() {},
      exponentialRampToValueAtTime() {},
      linearRampToValueAtTime: (v: number) => void gain.peaks.push(v),
    };
    gains.push(gain);
    return { gain, connect: (next: unknown) => next, disconnect() {} };
  }
  createOscillator() {
    return {
      frequency: { setValueAtTime() {}, exponentialRampToValueAtTime() {} },
      connect: (next: unknown) => next,
      start: () => void started++,
      stop() {},
    };
  }
}

test("does nothing without audio, when off or when muted", async () => {
  await playNotificationSound("chime", 0.5);
  Object.assign(globalThis, { AudioContext: FakeAudio });
  await playNotificationSound("off", 1);
  await playNotificationSound("chime", 0);
  await playNotificationSound("chime", NaN);
  assert.equal(contexts, 0);
});

test("every sound plays on one shared context at the given volume and cannot clip", async () => {
  for (const { id } of SOUNDS) {
    if (id === "off") continue;
    gains = [];
    started = 0;
    await playNotificationSound(id, 3);
    assert.ok(started >= 2, id);
    assert.equal(gains[0]!.value, 1);
    assert.ok(gains.slice(1).reduce((sum, g) => sum + Math.max(...g.peaks), 0) < 1, id);
  }
  gains = [];
  await playNotificationSound("bell", 0.3);
  assert.equal(gains[0]!.value, 0.3);
  assert.equal(contexts, 1);
  assert.equal(resumed, 1);
});

test("only known sounds are accepted from storage", () => {
  assert.ok(isSoundId("cosmic"));
  assert.ok(!isSoundId("gong"));
  assert.ok(!isSoundId(undefined));
});
