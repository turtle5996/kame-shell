// What the bridge does without Discord: audio conversion, text, and kame-core's API.

import http from 'node:http';
import https from 'node:https';
import { PassThrough } from 'node:stream';

/** What Discord sends and plays: 16-bit stereo at 48 kHz. */
export const DISCORD_RATE = 48_000;
/** What speech recognition works with internally; anything more is only larger. */
export const SPEECH_RATE = 16_000;
/** Jitter pre-buffer before starting Discord playback of live audio. */
export const LIVE_PREBUFFER_MS = 140;
/** Max wait before flushing a short live utterance smaller than the pre-buffer. */
export const LIVE_PREBUFFER_FLUSH_MS = 160;

const FACTOR = DISCORD_RATE / SPEECH_RATE;
const BYTES_PER_FRAME = 4;
const FRAME_NS = 20_000_000n;
const MUSIC_HIGH_WATER = 576 * 1024;
const MUSIC_LOW_WATER = 192 * 1024;
const FRAME_BYTES = (DISCORD_RATE / 50) * BYTES_PER_FRAME;
const MUSIC_PREBUFFER_BYTES = 4 * FRAME_BYTES;
const AGC_TARGET_RMS = 0.12;
const AGC_NOISE_FLOOR = 0.002;
const AGC_MIN_GAIN = 0.5;
const AGC_MAX_GAIN = 16;
const AGC_ATTACK_S = 0.03;
const AGC_RELEASE_S = 0.15;
const AGC_PEAK_CEILING = 0.95;

/** How long a piece of Discord's PCM lasts. */
export function pcmMillis(bytes) {
  return (bytes / BYTES_PER_FRAME / DISCORD_RATE) * 1000;
}

/**
 * Software automatic gain control for 16-bit mono PCM (in place), so quiet
 * Discord microphones reach normal speech level for Gemini Live VAD & STT.
 */
export function createSpeechAgc(sampleRate = SPEECH_RATE) {
  let gain = 1;
  return (pcm) => {
    const count = Math.floor(pcm.length / 2);
    if (count === 0) return pcm;
    let sum = 0;
    let peak = 0;
    for (let i = 0; i < count; i++) {
      const v = pcm.readInt16LE(i * 2) / 0x8000;
      sum += v * v;
      const a = v < 0 ? -v : v;
      if (a > peak) peak = a;
    }
    const level = Math.sqrt(sum / count);
    if (level > AGC_NOISE_FLOOR) {
      const desired = Math.min(AGC_MAX_GAIN, Math.max(AGC_MIN_GAIN, AGC_TARGET_RMS / level));
      const tau = desired < gain ? AGC_ATTACK_S : AGC_RELEASE_S;
      const alpha = 1 - Math.exp(-count / sampleRate / tau);
      gain += (desired - gain) * alpha;
    }
    const applied = peak > 0 ? Math.min(gain, AGC_PEAK_CEILING / peak) : gain;
    if (applied < gain) gain = applied;
    if (applied === 1) return pcm;
    for (let i = 0; i < count; i++) {
      const v = Math.round(pcm.readInt16LE(i * 2) * applied);
      pcm.writeInt16LE(Math.max(-32768, Math.min(32767, v)), i * 2);
    }
    return pcm;
  };
}

/**
 * 48 kHz stereo to 16 kHz mono, averaging the samples that become one.
 * Detects one-sided stereo microphones (one silent channel) so voice loudness
 * is not halved before reaching speech recognition or live VAD.
 */
export function toSpeechPcm(pcm, options) {
  const frames = Math.floor(pcm.length / BYTES_PER_FRAME / FACTOR);
  if (frames === 0) return Buffer.alloc(0);

  let leftEnergy = 0;
  let rightEnergy = 0;
  const totalStereoFrames = frames * FACTOR;
  for (let i = 0; i < totalStereoFrames; i++) {
    const l = pcm.readInt16LE(i * BYTES_PER_FRAME);
    const r = pcm.readInt16LE(i * BYTES_PER_FRAME + 2);
    leftEnergy += l * l;
    rightEnergy += r * r;
  }
  const leftRms = Math.sqrt(leftEnergy / totalStereoFrames);
  const rightRms = Math.sqrt(rightEnergy / totalStereoFrames);
  const pickLeftOnly = leftRms > 100 && rightRms < leftRms * 0.15;
  const pickRightOnly = rightRms > 100 && leftRms < rightRms * 0.15;

  const out = Buffer.alloc(frames * 2);
  for (let i = 0; i < frames; i++) {
    let sum = 0;
    const base = i * FACTOR * BYTES_PER_FRAME;
    if (pickLeftOnly) {
      for (let j = 0; j < FACTOR; j++) sum += pcm.readInt16LE(base + j * BYTES_PER_FRAME);
      out.writeInt16LE(Math.round(sum / FACTOR), i * 2);
    } else if (pickRightOnly) {
      for (let j = 0; j < FACTOR; j++) sum += pcm.readInt16LE(base + j * BYTES_PER_FRAME + 2);
      out.writeInt16LE(Math.round(sum / FACTOR), i * 2);
    } else {
      for (let j = 0; j < FACTOR * 2; j++) sum += pcm.readInt16LE(base + j * 2);
      out.writeInt16LE(Math.round(sum / (FACTOR * 2)), i * 2);
    }
  }
  if (options?.agc) options.agc(out);
  return out;
}

/** A WAV file with 16-bit mono samples. */
export function encodeWav(pcm, rate) {
  const header = Buffer.alloc(44);
  header.write('RIFF', 0);
  header.writeUInt32LE(36 + pcm.length, 4);
  header.write('WAVEfmt ', 8);
  header.writeUInt32LE(16, 16);
  header.writeUInt16LE(1, 20);
  header.writeUInt16LE(1, 22);
  header.writeUInt32LE(rate, 24);
  header.writeUInt32LE(rate * 2, 28);
  header.writeUInt16LE(2, 32);
  header.writeUInt16LE(16, 34);
  header.write('data', 36);
  header.writeUInt32LE(pcm.length, 40);
  return Buffer.concat([header, pcm]);
}

/**
 * A WAV file as PCM for Discord, so that the usual voices need no ffmpeg.
 * `null` if it is something else than 16-bit PCM with one or two channels.
 */
export function wavToDiscordPcm(wav) {
  if (wav.length < 12 || wav.toString('latin1', 0, 4) !== 'RIFF') return null;
  if (wav.toString('latin1', 8, 12) !== 'WAVE') return null;
  let format = null;
  let data = null;
  for (let at = 12; at + 8 <= wav.length && !data; ) {
    const id = wav.toString('latin1', at, at + 4);
    const size = wav.readUInt32LE(at + 4);
    const start = at + 8;
    if (id === 'fmt ' && start + 16 <= wav.length) {
      let tag = wav.readUInt16LE(start);
      // WAVE_FORMAT_EXTENSIBLE has the actual format further back.
      if (tag === 0xfffe && size >= 26 && start + 26 <= wav.length) {
        tag = wav.readUInt16LE(start + 24);
      }
      format = {
        tag,
        channels: wav.readUInt16LE(start + 2),
        rate: wav.readUInt32LE(start + 4),
        bits: wav.readUInt16LE(start + 14),
      };
    }
    // Programs that stream do not know the size in advance, hence the clamping.
    if (id === 'data') data = wav.subarray(start, Math.min(start + size, wav.length));
    at = start + size + (size % 2);
  }
  if (!format || !data || format.tag !== 1 || format.bits !== 16 || !format.rate) return null;
  const { channels, rate } = format;
  if (channels !== 1 && channels !== 2) return null;

  const frames = Math.floor(data.length / 2 / channels);
  const sample = (frame, channel) =>
    data.readInt16LE((Math.min(frame, frames - 1) * channels + (channel % channels)) * 2);
  const total = Math.floor((frames * DISCORD_RATE) / rate);
  const out = Buffer.alloc(total * BYTES_PER_FRAME);
  for (let i = 0; i < total; i++) {
    const position = (i * rate) / DISCORD_RATE;
    const before = Math.floor(position);
    const part = position - before;
    for (let channel = 0; channel < 2; channel++) {
      const value = sample(before, channel) * (1 - part) + sample(before + 1, channel) * part;
      out.writeInt16LE(Math.round(value), i * BYTES_PER_FRAME + channel * 2);
    }
  }
  return out;
}

/** 24 kHz mono s16le (Gemini Live output) upsampled 2x to 48 kHz stereo s16le. */
export function upsample24kMonoTo48kStereo(pcm) {
  const frames = Math.floor(pcm.length / 2);
  if (frames === 0) return Buffer.alloc(0);
  const out = Buffer.alloc(frames * 2 * BYTES_PER_FRAME);
  for (let i = 0; i < frames; i++) {
    const cur = pcm.readInt16LE(i * 2);
    const next = i + 1 < frames ? pcm.readInt16LE((i + 1) * 2) : cur;
    const mid = Math.round((cur + next) / 2);
    const offset = i * 2 * BYTES_PER_FRAME;
    out.writeInt16LE(cur, offset);
    out.writeInt16LE(cur, offset + 2);
    out.writeInt16LE(mid, offset + 4);
    out.writeInt16LE(mid, offset + 6);
  }
  return out;
}

/** How many milliseconds to wait after live voice failed again. */
export function liveRetryDelay(failures) {
  return Math.min(1000 * 3 ** failures, 60_000);
}

/** Builds the authenticated WebSocket URL for `/ws/voice/live`. */
export function liveWsUrl(baseUrl, token) {
  const url = new URL(`${baseUrl.replace(/\/+$/, '')}/ws/voice/live`);
  url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:';
  url.searchParams.set('token', token);
  return url.toString();
}

/** Builds the authenticated HTTP stream URL for a resolved live music track. */
export function musicStreamUrl(baseUrl, token, trackId, format = 'pcm') {
  const url = new URL(
    `${baseUrl.replace(/\/+$/, '')}/api/v1/voice/live/music/${encodeURIComponent(trackId)}/stream`,
  );
  url.searchParams.set('token', token);
  url.searchParams.set('format', format);
  return url.toString();
}

/** Mixes one 48 kHz stereo s16le voice frame and music frame with clamping. */
export function mixPcm48k(voice, music, musicGain = 1) {
  const len = Math.max(voice?.length ?? 0, music?.length ?? 0);
  if (len === 0) return Buffer.alloc(0);
  const out = Buffer.alloc(len);
  const samples = Math.floor(len / 2);
  for (let i = 0; i < samples; i++) {
    const offset = i * 2;
    const v = voice && offset + 2 <= voice.length ? voice.readInt16LE(offset) : 0;
    const m = music && offset + 2 <= music.length ? music.readInt16LE(offset) : 0;
    const mixed = Math.round(v + m * musicGain);
    out.writeInt16LE(Math.max(-32768, Math.min(32767, mixed)), offset);
  }
  return out;
}

class PcmFifo {
  #chunks = [];
  #offset = 0;
  bytes = 0;

  push(chunk) {
    if (!chunk || chunk.length === 0) return;
    this.#chunks.push(chunk);
    this.bytes += chunk.length;
  }

  pull(size) {
    if (this.bytes === 0) return null;
    const take = Math.min(size, this.bytes);
    const out = Buffer.alloc(take);
    let written = 0;
    while (written < take) {
      const head = this.#chunks[0];
      const avail = head.length - this.#offset;
      const copy = Math.min(avail, take - written);
      head.copy(out, written, this.#offset, this.#offset + copy);
      written += copy;
      this.#offset += copy;
      this.bytes -= copy;
      if (this.#offset === head.length) {
        this.#chunks.shift();
        this.#offset = 0;
      }
    }
    return out;
  }

  clear() {
    this.#chunks = [];
    this.#offset = 0;
    this.bytes = 0;
  }
}

/**
 * Single-stream 48 kHz stereo PCM mixer for Discord. Combines live AI voice and
 * music into one PassThrough stream with smooth ducking while the AI speaks.
 */
export function createAudioMixer({
  onStart,
  onMusicEnded,
  prebufferMs = LIVE_PREBUFFER_MS,
  duckLevel = 0.22,
  initialMusicVolume = 0.6,
  nowNs = process.hrtime.bigint,
}) {
  const prebufferBytes = Math.ceil((prebufferMs / 1000) * DISCORD_RATE * BYTES_PER_FRAME);
  const voice = new PcmFifo();
  const music = new PcmFifo();
  let stream = null;
  let timer = null;
  let voiceStarted = false;
  let musicReady = false;
  let musicPaused = false;
  let musicActive = false;
  let musicStarted = false;
  let pausedSource = null;
  let musicVolume = initialMusicVolume;
  let currentDuck = 1;
  let idleTicks = 0;

  const ensureStream = () => {
    if (stream && !stream.destroyed) return stream;
    stream = new PassThrough({ highWaterMark: 128 * 1024 });
    onStart(stream);
    return stream;
  };

  const stopStream = () => {
    if (timer) {
      clearTimeout(timer);
      timer = null;
    }
    voiceStarted = false;
    idleTicks = 0;
    if (stream) {
      const old = stream;
      stream = null;
      old.destroy();
    }
  };

  const finishMusic = () => {
    if (!musicStarted || musicActive || music.bytes !== 0) return;
    musicStarted = false;
    musicReady = false;
    onMusicEnded?.();
  };

  const clearMusic = () => {
    pausedSource = null;
    musicActive = false;
    musicStarted = false;
    musicPaused = false;
    musicReady = false;
    music.clear();
  };

  const tick = () => {
    if (!voiceStarted && voice.bytes >= prebufferBytes) voiceStarted = true;
    const voiceChunk = voiceStarted ? voice.pull(FRAME_BYTES) : null;
    if (!voiceChunk && voiceStarted && voice.bytes === 0) voiceStarted = false;

    // Keep partial frames queued until more input arrives, except at EOF.
    if (music.bytes >= MUSIC_PREBUFFER_BYTES) musicReady = true;
    if (music.bytes < FRAME_BYTES) musicReady = false;
    const canDrain = musicActive ? musicReady : music.bytes > 0;
    const musicChunk = !musicPaused && canDrain ? music.pull(FRAME_BYTES) : null;
    const hasVoice = Boolean(voiceChunk && voiceChunk.length > 0);
    const hasMusic = Boolean(musicChunk && musicChunk.length > 0);

    if (!hasVoice && !hasMusic) {
      idleTicks += 1;
      if (idleTicks >= 5) stopStream();
      return;
    }
    idleTicks = 0;

    const targetDuck = hasVoice ? duckLevel : 1;
    const step = hasVoice ? 0.35 : 0.08;
    currentDuck += (targetDuck - currentDuck) * step;

    const mixed = hasVoice && hasMusic
      ? mixPcm48k(voiceChunk, musicChunk, musicVolume * currentDuck)
      : hasVoice
        ? voiceChunk
        : mixPcm48k(null, musicChunk, musicVolume * currentDuck);

    const out = ensureStream();
    if (mixed.length === FRAME_BYTES) {
      out.write(mixed);
    } else {
      const padded = Buffer.alloc(FRAME_BYTES);
      mixed.copy(padded);
      out.write(padded);
    }
    // The existing playback clock drives flow control even when speech is mixed.
    if (pausedSource && music.bytes < MUSIC_LOW_WATER) {
      const source = pausedSource;
      pausedSource = null;
      source.resume();
    }
    finishMusic();
  };

  const ensureTimer = () => {
    if (timer) return;
    let deadline = nowNs() + FRAME_NS;
    const schedule = () => {
      const delay = Math.ceil(Number(deadline - nowNs()) / 1e6);
      timer = setTimeout(run, Math.max(1, delay));
      timer.unref?.();
    };
    const run = () => {
      const current = timer;
      // Recover one missed frame, then discard any remaining clock debt.
      for (let i = 0; i < 2 && nowNs() >= deadline; i++) {
        tick();
        if (timer !== current) return;
        deadline += FRAME_NS;
      }
      const now = nowNs();
      if (deadline <= now) deadline = now + FRAME_NS;
      schedule();
    };
    schedule();
  };

  return {
    pushVoice(pcm48k) {
      if (!pcm48k || pcm48k.length === 0) return;
      voice.push(pcm48k);
      ensureTimer();
    },
    pushMusic(pcm48k, source) {
      if (!pcm48k || pcm48k.length === 0) return;
      musicStarted = true;
      music.push(pcm48k);
      if (source && !pausedSource && music.bytes > MUSIC_HIGH_WATER) {
        pausedSource = source;
        source.pause();
      }
      ensureTimer();
    },
    setMusicActive(active) {
      musicActive = active;
      if (!active) {
        pausedSource = null;
        // HTTP EOF may arrive several seconds before the last sample plays.
        if (!musicPaused && music.bytes > 0) ensureTimer();
        finishMusic();
      }
    },
    setMusicPaused(paused) {
      musicPaused = paused;
      if (!paused && music.bytes > 0) ensureTimer();
    },
    setMusicVolume(volume) {
      musicVolume = Math.max(0, Math.min(1, volume));
    },
    clearMusic,
    resetVoice() {
      voice.clear();
      voiceStarted = false;
    },
    resetAll() {
      voice.clear();
      clearMusic();
      stopStream();
    },
    get musicBufferedBytes() {
      return music.bytes;
    },
    get hasMusic() {
      return musicActive || music.bytes > 0;
    },
  };
}

/** Buffers live transcript chunks per role so a turn is posted once, not word by word. */
export function createTranscriptBuffer() {
  let currentRole = null;
  let parts = [];
  const flush = () => {
    const text = parts.join('').trim();
    const role = currentRole;
    currentRole = null;
    parts = [];
    return role && text ? { role, text } : null;
  };
  const push = (role, text) => {
    if (!text) return null;
    let flushed = null;
    if (currentRole && currentRole !== role) flushed = flush();
    currentRole = role;
    parts.push(text);
    return flushed;
  };
  return { push, flush };
}

/** Pieces of 20 ms, so that encoding a long answer does not block everything else. */
export function* pcmFrames(pcm) {
  const size = (DISCORD_RATE / 50) * BYTES_PER_FRAME;
  for (let at = 0; at < pcm.length; at += size) yield pcm.subarray(at, at + size);
}

/**
 * Buffers the start of a live audio turn before handing a PassThrough stream to
 * Discord's AudioPlayer, absorbing WebSocket chunk jitter without underruns.
 */
export function createLiveAudioBuffer({
  onStart,
  prebufferMs = LIVE_PREBUFFER_MS,
  flushDelayMs = LIVE_PREBUFFER_FLUSH_MS,
}) {
  const prebufferBytes = Math.ceil((prebufferMs / 1000) * DISCORD_RATE * BYTES_PER_FRAME);
  let stream = null;
  let pending = [];
  let pendingBytes = 0;
  let flushTimer = null;

  const clearTimer = () => {
    if (!flushTimer) return;
    clearTimeout(flushTimer);
    flushTimer = null;
  };

  const writeFrames = (target, chunk) => {
    for (const frame of pcmFrames(chunk)) target.write(frame);
  };

  const start = () => {
    clearTimer();
    if (pendingBytes === 0) return;
    const next = new PassThrough({ highWaterMark: 128 * 1024 });
    const queued = pending;
    pending = [];
    pendingBytes = 0;
    for (const chunk of queued) writeFrames(next, chunk);
    stream = next;
    onStart(next);
  };

  const push = (pcm48k) => {
    if (!pcm48k || pcm48k.length === 0) return;
    if (stream && !stream.destroyed) {
      writeFrames(stream, pcm48k);
      return;
    }
    stream = null;
    pending.push(pcm48k);
    pendingBytes += pcm48k.length;
    if (pendingBytes >= prebufferBytes) {
      start();
    } else if (!flushTimer) {
      flushTimer = setTimeout(start, flushDelayMs);
      flushTimer.unref?.();
    }
  };

  const reset = () => {
    clearTimer();
    pending = [];
    pendingBytes = 0;
    if (stream) {
      const old = stream;
      stream = null;
      old.destroy();
    }
  };

  return { push, reset };
}

/** Parts of at most `max` characters, preferably whole lines or else words. */
export function splitText(text, max) {
  const parts = [];
  let rest = text.trim();
  while (rest.length > max) {
    const window = rest.slice(0, max + 1);
    const at = [window.lastIndexOf('\n'), window.lastIndexOf(' ')].find((i) => i >= max / 2);
    let end = at ?? max;
    // Not in the middle of an emoji.
    if (at === undefined && /[\uD800-\uDBFF]/.test(rest[end - 1])) end -= 1;
    parts.push(rest.slice(0, end).trimEnd());
    rest = rest.slice(end).replace(/^[\n ]/, '');
  }
  parts.push(rest);
  return parts.filter((part) => part.trim());
}

export class ApiError extends Error {
  constructor(status, message) {
    super(message);
    this.status = status;
  }
}

/**
 * Calls kame-core's JSON API (GET when `body` is undefined, otherwise POST).
 * Not with `fetch`, which gives up after five minutes without an answer, while
 * an AI may work for longer.
 */
export function kameApi(baseUrl, token) {
  const base = baseUrl.replace(/\/+$/, '');
  return (path, body, signal) =>
    new Promise((resolve, reject) => {
      const url = new URL(`${base}/api/v1${path}`);
      const isGet = body === undefined;
      const payload = isGet ? null : Buffer.from(JSON.stringify(body));
      const headers = {
        authorization: `Bearer ${token}`,
        ...(isGet ? {} : { 'content-type': 'application/json', 'content-length': payload.length }),
      };
      const client = url.protocol === 'https:' ? https : http;
      const request = client.request(
        url,
        { method: isGet ? 'GET' : 'POST', headers, signal },
        (response) => {
          const chunks = [];
          response.on('error', reject);
          response.on('data', (chunk) => chunks.push(chunk));
          response.on('end', () => {
            let reply = null;
            try {
              reply = JSON.parse(Buffer.concat(chunks).toString('utf8'));
            } catch {
              // Reported below.
            }
            const { statusCode } = response;
            if (statusCode >= 200 && statusCode < 300 && reply) return resolve(reply);
            const reason = reply?.error ?? `kame-core answered with status ${statusCode}`;
            return reject(new ApiError(statusCode, reason));
          });
        },
      );
      request.on('error', reject);
      if (payload) request.end(payload);
      else request.end();
    });
}
