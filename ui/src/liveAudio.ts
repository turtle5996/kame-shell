import type { MusicDuckingMode } from "./preferences";
import type { LiveFileItem } from "./types";

/** What both live backends take from the microphone. */
export const MIC_RATE = 16_000;
/** What both of them answer with, unless the event says otherwise. */
export const VOICE_RATE = 24_000;

export type LiveBackend = "gemini_live" | "openai_realtime";

export const LIVE_NAMES: Record<LiveBackend, string> = {
  gemini_live: "Gemini Live",
  openai_realtime: "OpenAI Realtime",
};

export const isLiveBackend = (value: unknown): value is LiveBackend =>
  typeof value === "string" && Object.hasOwn(LIVE_NAMES, value);

/** Use the echo-cancelled mic only to control playback. Never gate outgoing audio. */
export function musicDucker(mode: MusicDuckingMode = "smart") {
  let floor = 0.005;
  let holdUntil = -1;
  let lastTime = 0;
  let active = 0;
  let consonants = 0;
  return (level: number, now: number, samples?: Float32Array, sampleRate = MIC_RATE, aiSpeaking = false) => {
    if (mode === "off") return false;
    if (mode === "ai_only") return aiSpeaking;
    // Follow sustained speaker bleed slowly, so a new voice stands out.
    const elapsed = Math.max(0, Math.min(now - lastTime, 0.1));
    lastTime = now;
    const loud = level > Math.max(0.012, floor * 2.5);
    if (!samples) {
      // Level-only callers have no spectral information.
      if (loud) holdUntil = now + 0.65;
    } else if (loud && samples.length > 1) {
      let energy = 0;
      let difference = 0;
      for (let i = 1; i < samples.length; i++) {
        const x = samples[i]!;
        energy += x * x;
        difference += (x - samples[i - 1]!) ** 2;
      }
      // A first difference attenuates a steady hum. Scale its energy threshold
      // with the capture rate so the same consonants qualify at 16 and 48 kHz.
      const seconds = samples.length / sampleRate;
      const bright = difference > energy * (2 * Math.sin(Math.PI * 1100 / sampleRate)) ** 2;
      // A hum before a transient must not count toward the speech onset.
      consonants = Math.max(0, Math.min(0.18, consonants + seconds * (bright ? 1 : -0.35)));
      active = consonants > 0 ? active + seconds : 0;
      if (bright && active >= 0.18 && consonants >= 0.06) holdUntil = now + 0.65;
    } else {
      active = consonants = 0;
    }
    floor += (level - floor) * (1 - Math.exp(-elapsed / (level > floor ? 3 : 0.4)));
    return aiSpeaking || now < holdUntil;
  };
}

/** Call mode is always enabled so WebKit/OS echo cancellation and noise suppression stay active. */
export function micConstraints(micDeviceId: string): MediaTrackConstraints {
  return {
    echoCancellation: true,
    noiseSuppression: true,
    autoGainControl: true,
    // The system's microphone takes over while the chosen one is unplugged.
    ...(micDeviceId && { deviceId: { ideal: micDeviceId } }),
  };
}

/** One channel out of all of them: a USB microphone may speak into only one of its two. */
export function mixChannels(channels: readonly Float32Array[]): Float32Array {
  const first = channels[0] ?? new Float32Array();
  if (channels.length <= 1) return first;
  const mixed = new Float32Array(first.length);
  for (const channel of channels) {
    for (let i = 0; i < mixed.length; i++) mixed[i]! += channel[i]! / channels.length;
  }
  return mixed;
}

/** Loudness (RMS) of samples from -1 to 1. */
export function rms(samples: Float32Array): number {
  let sum = 0;
  for (const v of samples) sum += v * v;
  return samples.length ? Math.sqrt(sum / samples.length) : 0;
}

/** Speech is rarely louder than an RMS of 0.2, which fills the meter. */
export const toLevel = (loudness: number) => Math.min(1, loudness * 5);

const AGC_TARGET_RMS = 0.12;
const AGC_NOISE_FLOOR = 0.002;
const AGC_MIN_GAIN = 0.5;
const AGC_MAX_GAIN = 16;
const AGC_ATTACK_S = 0.03;
const AGC_RELEASE_S = 0.15;
const AGC_PEAK_CEILING = 0.95;

/**
 * Software automatic gain control for call-mode-off capture, so quiet USB mics
 * reach normal speech level without turning on OS Voice Processing (which ducks speakers).
 */
export function createAutoGain(sampleRate: number) {
  let gain = 1;
  return (samples: Float32Array) => {
    if (samples.length === 0) return;
    let sum = 0;
    let peak = 0;
    for (let i = 0; i < samples.length; i++) {
      const v = samples[i]!;
      sum += v * v;
      const a = v < 0 ? -v : v;
      if (a > peak) peak = a;
    }
    const level = Math.sqrt(sum / samples.length);
    if (level > AGC_NOISE_FLOOR) {
      const desired = Math.min(AGC_MAX_GAIN, Math.max(AGC_MIN_GAIN, AGC_TARGET_RMS / level));
      const tau = desired < gain ? AGC_ATTACK_S : AGC_RELEASE_S;
      const alpha = 1 - Math.exp(-samples.length / sampleRate / tau);
      gain += (desired - gain) * alpha;
    }
    const applied = peak > 0 ? Math.min(gain, AGC_PEAK_CEILING / peak) : gain;
    if (applied < gain) gain = applied;
    if (applied === 1) return;
    for (let i = 0; i < samples.length; i++) samples[i] = samples[i]! * applied;
  };
}

/**
 * Turns a stream of microphone samples into 16-bit chunks at another rate. Each
 * output sample is the average of the time it covers, across calls too.
 */
export function pcmChunker(from: number, to: number, chunkSize: number, onChunk: (pcm: Int16Array<ArrayBuffer>) => void) {
  const span = from / to;
  let sum = 0;
  let covered = 0;
  let chunk = new Int16Array(chunkSize);
  let length = 0;
  return (samples: Float32Array) => {
    for (const sample of samples) {
      let left = 1;
      while (covered + left >= span) {
        const used = span - covered;
        const value = Math.max(-1, Math.min(1, (sum + sample * used) / span));
        chunk[length++] = Math.round(value * 0x7fff);
        left -= used;
        sum = 0;
        covered = 0;
        if (length === chunkSize) {
          onChunk(chunk);
          chunk = new Int16Array(chunkSize);
          length = 0;
        }
      }
      sum += sample * left;
      covered += left;
    }
  };
}

/** Every platform this runs on is little-endian, as the format is. */
export function encodePcm(pcm: Int16Array<ArrayBuffer>): string {
  let binary = "";
  for (const byte of new Uint8Array(pcm.buffer, pcm.byteOffset, pcm.byteLength)) binary += String.fromCharCode(byte);
  return btoa(binary);
}

export function decodePcm(base64: string): Float32Array<ArrayBuffer> {
  const binary = atob(base64);
  const samples = new Float32Array(binary.length >> 1);
  for (let i = 0; i < samples.length; i++) {
    const value = binary.charCodeAt(2 * i) | (binary.charCodeAt(2 * i + 1) << 8);
    samples[i] = (value >= 0x8000 ? value - 0x10000 : value) / 0x8000;
  }
  return samples;
}

/** The bytes of a `speech` message, which are a whole audio file. */
export function decodeFile(base64: string): ArrayBuffer {
  return Uint8Array.from(atob(base64), (c) => c.charCodeAt(0)).buffer;
}

/**
 * Uses what asynchronous work gives in the order the work came. `reset` forgets
 * what has not been used yet. Work that fails is skipped.
 */
export function inOrder<T>(use: (value: T) => void) {
  let chain = Promise.resolve();
  let generation = 0;
  return {
    push(work: () => Promise<T>) {
      const mine = generation;
      chain = chain
        .then(async () => {
          if (mine !== generation) return;
          const value = await work();
          if (mine === generation) use(value);
        })
        .catch(() => {});
    },
    reset() {
      generation++;
      // What was forgotten may never finish.
      chain = Promise.resolve();
    },
  };
}

/** What was said in one turn. */
export interface TranscriptLine {
  role: "user" | "assistant";
  text: string;
}

/** Something said or done in a call, shaped like a LiveCallEntry. */
export interface CallLine {
  kind: "transcript" | "tool";
  /** `user` or `assistant` for a transcript; `call` or `result` for a tool. */
  role: string | null;
  tool_name?: string | null;
  text: string;
}

/** Messages of the server on `/ws/voice/live`; LiveServerMsg in kame-protocol. */
export type LiveEvent =
  /** The first one, unless it is an error. Nothing is heard before it. */
  | { type: "ready"; backend: string; model: string; sample_rate: number }
  | { type: "audio"; data: string; sample_rate: number }
  /** Instead of `audio`, if the voice settings have TTS say the answers. */
  | { type: "speech"; mime_type: string; data: string }
  | ({ type: "transcript" } & TranscriptLine)
  | { type: "interrupted" }
  | { type: "tool_status"; name: string; status: "running" | "done"; summary?: string }
  /** Sets the on-screen Live2D avatar's expression or reaction. */
  | { type: "expression"; expression: string }
  /** Starts or stops sharing the screen. */
  | { type: "screen_stream"; active: boolean }
  /** Whether what the user says is being written to a note, and for whom. */
  | { type: "note_recording"; active: boolean; target?: string }
  /** A note or file was added to the live box. */
  | { type: "file_added"; file: LiveFileItem }
  /** Controls the separate stereo music stream. */
  | {
      type: "music";
      action: "play" | "pause" | "resume" | "stop" | "volume" | "autoplay";
      autoplay?: boolean;
      track_id?: string;
      url?: string;
      playlist_id?: string;
      playlist_name?: string;
      queue_index?: number;
      queue_len?: number;
      title?: string;
      channel?: string;
      duration_secs?: number;
      volume?: number;
    }
  /** The call was ended cleanly (e.g. the AI hung up when asked). */
  | { type: "ended" }
  /** The connection closes afterwards if the call cannot go on. */
  | { type: "error"; message: string };

const TOOL_TEXT: Record<string, string> = {
  kame_ask_node: "⚡ 서버에 요청 중…",
  kame_spawn_worker: "⚡ 워커 시작 중…",
  kame_end_call: "⚡ 통화 종료 중…",
  kame_live_stream: "⚡ 화면 공유 전환 중…",
  kame_voice_note: "⚡ 음성 메모 전달 중…",
  kame_live_file: "⚡ 라이브 파일 처리 중…",
  kame_music: "⚡ 음악 제어 중…",
};

/** Tools can run at the same time, even the same one twice. */
export function trackTools(running: string[], name: string, done: boolean): string[] {
  if (!done) return [...running, name];
  const at = running.indexOf(name);
  return at < 0 ? running : running.toSpliced(at, 1);
}

/** What the AI is doing right now; empty when it is nothing. */
export function toolText(running: string[]): string {
  const last = running.at(-1);
  if (!last) return "";
  const more = running.length > 1 ? ` (${running.length})` : "";
  return `${TOOL_TEXT[last] ?? `⚡ ${last} 실행 중…`}${more}`;
}
