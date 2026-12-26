import type WebRtcAec3 from "@ennuicastr/webrtcaec3.js";

type Aec3Module = WebRtcAec3.WebRtcAec3;

/**
 * WebRTC's echo canceller. Instantiated here, as the package would `fetch` its file, which the app's CSP
 * forbids, and reload the page if that fails. Each call has a module of its own, so nothing outlives it.
 */
export async function loadAec3(): Promise<Aec3Module> {
  // The package puts its WASM, as a data URL, into this global without declaring it, which a bundle does not allow.
  const shared = globalThis as { WebRtcAec3Wasm?: string };
  shared.WebRtcAec3Wasm ??= "";
  // Apart from the bundle, as only calls without call mode need it.
  const { default: load } = await import("@ennuicastr/webrtcaec3.js");
  const url = shared.WebRtcAec3Wasm;
  const binary = Uint8Array.from(atob(url.slice(url.indexOf(",") + 1)), (c) => c.charCodeAt(0));
  const create = load as unknown as (config: object) => Promise<Aec3Module>;
  return new Promise((resolve, reject) => {
    create({
      instantiateWasm(imports: WebAssembly.Imports, receive: (instance: WebAssembly.Instance) => void) {
        WebAssembly.instantiate(binary, imports).then(({ instance }) => receive(instance), reject);
        return {};
      },
    }).then(resolve, reject);
  });
}

/** How long what was played can still be asked for. */
const HISTORY_S = 1;

/** What the speaker plays and when, on the clock of its AudioContext. */
export function createPlaybackReference(rate: number, initialVolume: number) {
  /** In frames of that clock; `end` moves forward when playback is cut short. */
  let pieces: { start: number; end: number; samples: Float32Array; step: number }[] = [];
  let volumes = [{ from: -Infinity, volume: initialVolume }];
  const toFrame = (time: number) => Math.round(time * rate);
  return {
    add(samples: Float32Array, sampleRate: number, startTime: number) {
      const start = toFrame(startTime);
      const step = sampleRate / rate;
      pieces.push({ start, end: start + Math.round(samples.length / step), samples, step });
    },
    setVolume(volume: number, time: number) {
      volumes.push({ from: toFrame(time), volume });
    },
    /** Nothing is played from then on. */
    cut(time: number) {
      const at = toFrame(time);
      pieces = pieces.filter((piece) => piece.start < at);
      for (const piece of pieces) piece.end = Math.min(piece.end, at);
    },
    /** Fills `out` with what was played from a frame on. */
    read(from: number, out: Float32Array) {
      out.fill(0);
      const oldest = from - HISTORY_S * rate;
      if (pieces.length && pieces[0]!.end < oldest) pieces = pieces.filter((piece) => piece.end >= oldest);
      while (volumes.length > 1 && volumes[1]!.from < oldest) volumes.shift();
      for (const { start, end, samples, step } of pieces) {
        const first = Math.max(start, from);
        const last = Math.min(end, from + out.length);
        for (let frame = first; frame < last; frame++) {
          const at = (frame - start) * step;
          const i = Math.floor(at);
          const a = samples[i] ?? 0;
          out[frame - from]! += at === i ? a : a + ((samples[i + 1] ?? 0) - a) * (at - i);
        }
      }
      let v = 0;
      for (let i = 0; i < out.length; i++) {
        while (v + 1 < volumes.length && volumes[v + 1]!.from <= from + i) v++;
        // The speaker clips what is too loud, too.
        out[i] = Math.max(-1, Math.min(1, out[i]! * volumes[v]!.volume));
      }
    },
    clear() {
      pieces = [];
      volumes = volumes.slice(-1);
    },
  };
}

export type PlaybackReference = ReturnType<typeof createPlaybackReference>;

/** The clocks of microphone and speaker may be this far apart until the reference jumps; the AEC follows the rest. */
const CLOCK_TOLERANCE_S = 0.01;
/** So far apart, one of them has stood still. */
const CLOCK_JUMP_S = 0.1;
/** Readings of the clocks that are averaged, as each is only as exact as an audio buffer: about 4 s. */
const CLOCK_READINGS = 100;
/** Only a muted microphone is completely silent for this long; one with a noise gate is between words. */
const MUTED_S = 0.4;
/** Below speech. A microphone's DC offset would keep AEC3 from finding the echo. */
const HIGH_PASS_HZ = 60;

interface EchoRates {
  mic: number;
  /** Of the AudioContext that plays, which is also the clock of the reference. */
  played: number;
  /** 16, 32 or 48 kHz. */
  out: number;
}

/**
 * Removes what the speaker played from what the microphone heard. The delay between them is found by AEC3 itself,
 * up to about half a second; the reference only has to be steady against the microphone.
 */
export function createEchoCanceller(module: Aec3Module, reference: PlaybackReference, rates: EchoRates) {
  const { mic: micRate, played: playRate, out: outRate } = rates;
  const aec = new module.AEC3(outRate, 1, 1);
  // AEC3 works in steps of 10 ms.
  const mic = new Float32Array(Math.floor(micRate / 100));
  const played = new Float32Array(Math.floor(playRate / 100));
  const micOptions = { sampleRateIn: micRate };
  const playOptions = { sampleRateIn: playRate };
  let filled = 0;
  let nextMic = NaN;
  let nextPlayed = 0;
  let lag = 0;
  let readings = 0;
  const pole = Math.exp((-2 * Math.PI * HIGH_PASS_HZ) / micRate);
  /** Seconds of complete silence so far. */
  let silent = 0;
  let lastIn = 0;
  let lastOut = 0;

  const follow = (frame: number, clockOffset: number) => {
    const target = ((frame - filled) / micRate + clockOffset) * playRate;
    const now = target - nextPlayed;
    if (frame !== nextMic || Math.abs(now) > CLOCK_JUMP_S * playRate) {
      nextPlayed = Math.round(target);
      lag = 0;
      readings = 0;
      return;
    }
    readings = Math.min(readings + 1, CLOCK_READINGS);
    lag += (now - lag) / readings;
    if (Math.abs(lag) > CLOCK_TOLERANCE_S * playRate) {
      nextPlayed += Math.round(lag);
      lag = 0;
    }
  };

  return {
    /**
     * @param frame Of the first sample, on the clock of the microphone's AudioContext.
     * @param clockOffset Seconds that the speaker's clock is ahead of the microphone's.
     * @returns What is left, at the `out` rate.
     */
    process(samples: Float32Array, frame: number, clockOffset: number): Float32Array {
      silent = samples.every((v) => v === 0) ? silent + samples.length / micRate : 0;
      if (silent > MUTED_S) {
        // AEC3 would learn that there is no echo, and let it through afterwards.
        nextMic = NaN;
        filled = 0;
        return new Float32Array(Math.round((samples.length / micRate) * outRate));
      }
      follow(frame, clockOffset);
      nextMic = frame + samples.length;
      const steps = Math.floor((filled + samples.length) / mic.length);
      const size = outRate / 100;
      const out = new Float32Array(steps * size);
      const clean = samples.map((v) => {
        lastOut = v - lastIn + pole * lastOut;
        lastIn = v;
        return lastOut;
      });
      let at = 0;
      for (let step = 0; step < steps; step++) {
        const end = at + mic.length - filled;
        mic.set(clean.subarray(at, end), filled);
        at = end;
        filled = 0;
        reference.read(nextPlayed, played);
        nextPlayed += played.length;
        aec.analyze([played], playOptions);
        aec.process([out.subarray(step * size, (step + 1) * size)], [mic], micOptions);
      }
      mic.set(clean.subarray(at), filled);
      filled += samples.length - at;
      return out;
    },
    dispose() {
      aec.free();
    },
  };
}

export type EchoCanceller = ReturnType<typeof createEchoCanceller>;
