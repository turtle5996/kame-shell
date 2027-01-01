import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { liveVoiceUrl, type LiveVoiceContextParams } from "./api";
import {
  decodeFile,
  decodePcm,
  encodePcm,
  inOrder,
  isLiveBackend,
  micConstraints,
  musicDucker,
  MIC_RATE,
  mixChannels,
  pcmChunker,
  rms,
  toLevel,
  toolText,
  trackTools,
  VOICE_RATE,
  type CallLine,
  type LiveBackend,
  type LiveEvent,
  type TranscriptLine,
} from "./liveAudio";
import { getPreferences, usePreferences } from "./preferences";
import { loadLive2DExpressions } from "./characterStore";
import { liveFileNotice } from "./liveFiles";
import { shareScreen } from "./screenShare";
import { setLiveCallActive } from "./sound";
import type { AvatarInteraction, OverlayAttachment } from "./overlayProtocol";
import type { LiveFileItem } from "./types";

export type LiveStatus = "idle" | "connecting" | "live" | "error";

/** Expression requested by the AI during a live call. */
export interface AvatarExpression {
  name: string;
  seq: number;
}

/** Loudness from 0 to 1 right now. */
export interface LiveLevels {
  mic: number;
  ai: number;
}

const CHUNK = MIC_RATE / 10; // 100 ms
/** About 3 s of speech: on a connection this slow, newer words matter more. */
const MAX_WAITING = 128 * 1024;
/** Before the first samples of an answer, so that the next ones arrive in time. */
const LEAD_S = 0.05;
const SILENT: LiveLevels = { mic: 0, ai: 0 };
const CONNECT_TIMEOUT_MS = 8_000;
const RECONNECT_DELAYS_MS = [500, 1000, 2000, 4000, 5000];
const DISCONNECTED = "라이브 통화 연결이 끊어졌습니다.";
const UNREACHABLE = "라이브 통화에 연결하지 못했습니다. 서버가 실시간 통화를 지원하는 버전인지 확인하세요.";

/**
 * Mixes the microphone to mono on the audio thread and hands it over in blocks.
 * Loaded from a Blob, so that the bundle needs no script file of its own.
 */
const CAPTURE_WORKLET = `
registerProcessor("kame-capture", class extends AudioWorkletProcessor {
  block = new Float32Array(2048);
  length = 0;
  process([channels]) {
    if (!channels || channels.length === 0) return true;
    const size = channels[0].length;
    for (let i = 0; i < size; i++) {
      let sum = 0;
      for (const channel of channels) sum += channel[i];
      this.block[this.length++] = sum / channels.length;
      if (this.length === this.block.length) {
        this.port.postMessage(this.block, [this.block.buffer]);
        this.block = new Float32Array(2048);
        this.length = 0;
      }
    }
    return true;
  }
});
`;

/** macOS may suspend or interrupt audio on its own. */
const resumeAudio = (context: AudioContext) => {
  if (context.state !== "running" && context.state !== "closed") void context.resume().catch(() => {});
};

interface Call {
  mute: (muted: boolean) => void;
  setMicVolume: (volume: number) => void;
  setVoiceVolume: (volume: number) => void;
  levels: () => LiveLevels;
  sendText: (text: string, attachments?: OverlayAttachment[]) => boolean;
  sendInteraction: (kind: AvatarInteraction) => void;
  stopScreenShare: () => void;
  end: () => void;
}

interface Handlers {
  context?: LiveVoiceContextParams;
  onEvent: (event: LiveEvent) => void;
  onScreenShare: (active: boolean, error?: string) => void;
  onMusicError?: (message: string) => void;
  /** The server ended the call cleanly. */
  onEnd: () => void;
  /** The connection was lost and is being restored, or is back. */
  onReconnecting: (reconnecting: boolean) => void;
  /** The call is over without the user having ended it. */
  onFail: (message: string) => void;
}

const openMicrophone = async () => {
  if (!navigator.mediaDevices) throw new Error("이 환경에서는 마이크를 사용할 수 없습니다.");
  const { micDeviceId } = getPreferences();
  const media = navigator.mediaDevices;
  return media
    .getUserMedia({ audio: micConstraints(micDeviceId) })
    .catch((e: DOMException) => {
      if (e.name !== "OverconstrainedError") throw e;
      return media.getUserMedia({ audio: micDeviceId ? { deviceId: { ideal: micDeviceId } } : true });
    })
    .catch((e: DOMException) => {
      throw new Error(
        e.name === "NotFoundError"
          ? "연결된 마이크가 없습니다."
          : "마이크를 사용할 수 없습니다. 시스템 설정에서 마이크 권한을 허용하세요.",
      );
    });
};

/** Plays the pieces of an answer one right after the other, plus optional ducked music. */
function createPlayer(context: AudioContext, initialVolume: number, onMusicError?: (message: string) => void) {
  const reportMusicError = (detail: string, err?: unknown) => {
    console.warn("[music]", detail, err ?? "");
    onMusicError?.(detail);
  };
  const gain = context.createGain();
  gain.gain.value = initialVolume;
  const musicGain = context.createGain();
  let musicVolume = 0.6;
  musicGain.gain.value = musicVolume;
  const analyser = context.createAnalyser();
  analyser.fftSize = 1024;
  gain.connect(analyser);
  analyser.connect(context.destination);
  musicGain.connect(context.destination);
  const window = new Float32Array(analyser.fftSize);
  const sources = new Set<AudioBufferSourceNode>();
  let nextPlayTime = 0;

  // Streamed PCM music playback avoids WebKit/WKWebView bugs with
  // cross-origin chunked HTMLAudioElement + MediaElementAudioSourceNode.
  const MUSIC_SAMPLE_RATE = 48_000;
  const MUSIC_FRAME_BYTES = 4; // 2 channels * 16-bit LE
  const MUSIC_MIN_BUFFER_SECS = 0.35;
  interface MusicChunk {
    left: Float32Array<ArrayBuffer>;
    right: Float32Array<ArrayBuffer>;
    offset: number;
  }
  interface MusicSession {
    abort: AbortController;
    paused: boolean;
    ended: boolean;
    started: boolean;
    nextTime: number;
    queue: MusicChunk[];
    active: Set<AudioBufferSourceNode>;
    scheduled: Array<{ node: AudioBufferSourceNode; chunk: MusicChunk; startTime: number; startOffset: number }>;
  }
  let music: MusicSession | undefined;

  const detectSpeech = musicDucker();
  let speaking = false;
  let lastTarget = musicVolume;
  const updateDucking = () => {
    const target = musicVolume * (speaking ? 0.1 : sources.size > 0 ? 0.22 : 1);
    if (target === lastTarget) return;
    const now = context.currentTime;
    musicGain.gain.cancelAndHoldAtTime?.(now);
    musicGain.gain.setTargetAtTime(target, now, target < lastTarget ? 0.025 : 0.25);
    lastTarget = target;
  };

  const queuedMusicSecs = (session: MusicSession) => {
    let frames = 0;
    for (const chunk of session.queue) frames += chunk.left.length - chunk.offset;
    return frames / MUSIC_SAMPLE_RATE;
  };

  const pumpMusic = (session: MusicSession) => {
    if (music !== session || session.paused) return;
    if (!session.started) {
      if (!session.ended && queuedMusicSecs(session) < MUSIC_MIN_BUFFER_SECS) return;
      session.started = true;
      session.nextTime = context.currentTime + 0.05;
    }
    const now = context.currentTime;
    if (session.nextTime < now) session.nextTime = now + 0.02;
    const horizon = now + 0.75;
    while (session.queue.length > 0 && session.nextTime < horizon) {
      const chunk = session.queue.shift();
      if (!chunk) break;
      const frames = chunk.left.length - chunk.offset;
      if (frames <= 0) continue;
      const buffer = context.createBuffer(2, frames, MUSIC_SAMPLE_RATE);
      buffer.copyToChannel(chunk.left.subarray(chunk.offset), 0);
      buffer.copyToChannel(chunk.right.subarray(chunk.offset), 1);
      const node = context.createBufferSource();
      node.buffer = buffer;
      node.connect(musicGain);
      const startTime = session.nextTime;
      const startOffset = chunk.offset;
      const entry = { node, chunk, startTime, startOffset };
      session.active.add(node);
      session.scheduled.push(entry);
      node.onended = () => {
        session.active.delete(node);
        const idx = session.scheduled.indexOf(entry);
        if (idx >= 0) session.scheduled.splice(idx, 1);
        pumpMusic(session);
        if (session.ended && session.queue.length === 0 && session.active.size === 0 && music === session) {
          music = undefined;
        }
      };
      node.start(startTime);
      session.nextTime = startTime + buffer.duration;
    }
  };

  const stopMusicNodes = (session: MusicSession, preservePosition: boolean) => {
    const now = context.currentTime;
    const restore: MusicChunk[] = [];
    for (const entry of session.scheduled) {
      entry.node.onended = null;
      try {
        entry.node.stop();
      } catch {}
      if (preservePosition) {
        const played = Math.max(0, Math.floor((now - entry.startTime) * MUSIC_SAMPLE_RATE));
        const newOffset = Math.min(entry.chunk.left.length, entry.startOffset + played);
        if (newOffset < entry.chunk.left.length) {
          restore.push({ left: entry.chunk.left, right: entry.chunk.right, offset: newOffset });
        }
      }
    }
    session.active.clear();
    session.scheduled.length = 0;
    if (preservePosition && restore.length > 0) {
      session.queue.unshift(...restore);
    }
  };

  const stopMusic = () => {
    if (!music) return;
    const prev = music;
    music = undefined;
    prev.abort.abort();
    stopMusicNodes(prev, false);
    prev.queue.length = 0;
  };

  const schedule = (buffer: AudioBuffer) => {
    const source = context.createBufferSource();
    source.buffer = buffer;
    source.connect(gain);
    source.onended = () => {
      sources.delete(source);
      updateDucking();
    };
    sources.add(source);
    updateDucking();
    if (nextPlayTime < context.currentTime) nextPlayTime = context.currentTime + LEAD_S;
    source.start(nextPlayTime);
    nextPlayTime += buffer.duration;
  };
  const files = inOrder(schedule);
  return {
    hear(level: number) {
      speaking = detectSpeech(level, context.currentTime);
      updateDucking();
    },
    play(samples: Float32Array<ArrayBuffer>, rate: number) {
      if (samples.length === 0) return;
      resumeAudio(context);
      const buffer = context.createBuffer(1, samples.length, rate);
      buffer.copyToChannel(samples, 0);
      schedule(buffer);
    },
    /** A whole audio file, such as what TTS made. */
    playFile(data: string) {
      resumeAudio(context);
      files.push(async () => context.decodeAudioData(decodeFile(data)));
    },
    playMusic(streamUrl: string, title?: string) {
      stopMusic();
      resumeAudio(context);
      const label = title ? `'${title}'` : "음악";
      const session: MusicSession = {
        abort: new AbortController(),
        paused: false,
        ended: false,
        started: false,
        nextTime: 0,
        queue: [],
        active: new Set(),
        scheduled: [],
      };
      music = session;
      updateDucking();

      void (async () => {
        let res: Response;
        try {
          res = await fetch(streamUrl, { signal: session.abort.signal });
        } catch (err) {
          if (music !== session || session.abort.signal.aborted) return;
          const detail = err instanceof Error ? err.message : String(err);
          reportMusicError(`${label} 재생 연결 실패: ${detail}`, err);
          music = undefined;
          return;
        }
        if (music !== session) return;
        if (!res.ok) {
          let detail = `HTTP ${res.status}`;
          try {
            const text = (await res.text()).trim();
            if (text) {
              try {
                const parsed = JSON.parse(text) as { error?: string; message?: string };
                detail = parsed.error || parsed.message || text;
              } catch {
                detail = text;
              }
            }
          } catch {}
          if (music !== session) return;
          reportMusicError(`${label} 재생 실패: ${detail}`);
          music = undefined;
          return;
        }
        const reader = res.body?.getReader();
        if (!reader) {
          reportMusicError(`${label} 오디오 스트림을 열지 못했습니다.`);
          music = undefined;
          return;
        }
        let carry = new Uint8Array(0);
        let totalFrames = 0;
        try {
          while (music === session) {
            const { value, done } = await reader.read();
            if (done) break;
            if (!value || value.byteLength === 0) continue;
            let bytes = value;
            if (carry.byteLength > 0) {
              const merged = new Uint8Array(carry.byteLength + value.byteLength);
              merged.set(carry, 0);
              merged.set(value, carry.byteLength);
              bytes = merged;
            }
            const usable = bytes.byteLength - (bytes.byteLength % MUSIC_FRAME_BYTES);
            carry = usable < bytes.byteLength ? bytes.slice(usable) : new Uint8Array(0);
            if (usable === 0) continue;
            const frames = usable / MUSIC_FRAME_BYTES;
            const left = new Float32Array(frames);
            const right = new Float32Array(frames);
            const view = new DataView(bytes.buffer, bytes.byteOffset, usable);
            for (let i = 0; i < frames; i++) {
              left[i] = view.getInt16(i * 4, true) / 32768;
              right[i] = view.getInt16(i * 4 + 2, true) / 32768;
            }
            totalFrames += frames;
            session.queue.push({ left, right, offset: 0 });
            pumpMusic(session);
            // Backpressure: don't buffer more than ~15s in memory while paused or far ahead.
            while (music === session && (session.paused || queuedMusicSecs(session) > 15)) {
              await new Promise<void>((resolve) => setTimeout(resolve, 150));
            }
          }
        } catch (err) {
          if (music !== session || session.abort.signal.aborted) return;
          const detail = err instanceof Error ? err.message : String(err);
          reportMusicError(`${label} 스트림 수신 오류: ${detail}`, err);
        } finally {
          try {
            reader.releaseLock();
          } catch {}
        }
        if (music !== session) return;
        session.ended = true;
        if (totalFrames === 0) {
          reportMusicError(`${label} 재생 실패: 받은 오디오 데이터가 없습니다.`);
          music = undefined;
          return;
        }
        pumpMusic(session);
        if (!session.paused && session.queue.length === 0 && session.active.size === 0) {
          music = undefined;
        }
      })();
    },
    pauseMusic() {
      if (!music || music.paused) return;
      music.paused = true;
      stopMusicNodes(music, true);
    },
    resumeMusic() {
      if (!music || !music.paused) return;
      resumeAudio(context);
      music.paused = false;
      music.nextTime = context.currentTime + 0.05;
      pumpMusic(music);
    },
    stopMusic,
    setMusicVolume(volume: number) {
      musicVolume = Math.max(0, Math.min(1, volume));
      updateDucking();
    },
    setVolume(volume: number) {
      gain.gain.value = volume;
    },
    /** Barge-in: silence AI voice at once while keeping music playing. */
    stop() {
      files.reset();
      for (const source of sources) {
        source.onended = null;
        try {
          source.stop();
        } catch {}
        source.disconnect();
      }
      sources.clear();
      nextPlayTime = 0;
      updateDucking();
    },
    level() {
      if (sources.size === 0) return 0;
      analyser.getFloatTimeDomainData(window);
      return toLevel(rms(window));
    },
  };
}

/** Call it from a click: browsers keep audio that starts by itself silent. */
function openCall({ context, onEvent, onScreenShare, onMusicError, onEnd, onReconnecting, onFail }: Handlers): Call {
  // At the rate of the answers, so that no piece is resampled on its own, which would click.
  let output: AudioContext;
  try {
    output = new AudioContext({ sampleRate: VOICE_RATE });
  } catch {
    output = new AudioContext();
  }
  resumeAudio(output);
  const initialPrefs = getPreferences();
  const player = createPlayer(output, initialPrefs.liveVoiceVolume, onMusicError);

  let stream: MediaStream | undefined;
  let socket: WebSocket | undefined;
  /** The server has said `ready` on the current socket. */
  let socketReady = false;
  let everReady = false;
  /** Counts the connections, so that a given up one is not listened to. */
  let attempt = 0;
  let retries = 0;
  let retryTimer: ReturnType<typeof setTimeout> | undefined;
  let connectTimer: ReturnType<typeof setTimeout> | undefined;
  /** The screen was being shared when the connection dropped. */
  let lostShare = false;
  const callId = crypto.randomUUID?.() ?? `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`;
  let params: LiveVoiceContextParams = { ...context, callId };
  // Made once the microphone is open, to match its device.
  let input: AudioContext | undefined;
  // Held until the end: WebKit may collect a node nobody refers to, which then hears silence.
  let source: MediaStreamAudioSourceNode | undefined;
  let captureNode: AudioWorkletNode | ScriptProcessorNode | undefined;
  let sinkGain: GainNode | undefined;
  let workletUrl: string | undefined;
  let ended = false;
  let muted = false;
  let micGain = initialPrefs.micVolume;
  let micLevel = 0;
  let endShare: (() => void) | undefined;

  const stopSharing = () => {
    endShare?.();
    endShare = undefined;
    onScreenShare(false);
  };
  /** The server drops frames from then on. */
  const tellNotSharing = () => {
    if (socket?.readyState === WebSocket.OPEN) socket.send(JSON.stringify({ type: "screen_stream", active: false }));
  };
  const startSharing = () => {
    if (endShare) return;
    onScreenShare(true);
    endShare = shareScreen({
      ready: () => socketReady && socket?.readyState === WebSocket.OPEN && socket.bufferedAmount <= MAX_WAITING,
      send: (frame) => socket?.send(JSON.stringify({ type: "video_frame", ...frame })),
      onStop: (error) => {
        endShare = undefined;
        tellNotSharing();
        onScreenShare(false, error);
      },
    });
  };

  const end = () => {
    if (ended) return;
    ended = true;
    clearTimeout(retryTimer);
    clearTimeout(connectTimer);
    stopSharing();
    if (captureNode) {
      if ("port" in captureNode) captureNode.port.onmessage = null;
      else captureNode.onaudioprocess = null;
    }
    source?.disconnect();
    captureNode?.disconnect();
    sinkGain?.disconnect();
    if (workletUrl) URL.revokeObjectURL(workletUrl);
    stream?.getTracks().forEach((track) => track.stop());
    player.stopMusic();
    player.stop();
    socket?.close(1000, "user_hangup");
    void input?.close();
    void output.close();
  };
  const fail = (message: string) => {
    if (ended) return;
    end();
    onFail(message);
  };
  // Silence still goes out, so the AI can tell that the user has finished.
  const applyMute = () => stream?.getAudioTracks().forEach((track) => (track.enabled = !muted));

  const capture = async (context: AudioContext, microphone: MediaStream) => {
    const push = pcmChunker(context.sampleRate, MIC_RATE, CHUNK, (pcm) => {
      if (!socketReady || socket?.readyState !== WebSocket.OPEN || socket.bufferedAmount > MAX_WAITING) return;
      socket.send(JSON.stringify({ type: "audio", data: encodePcm(pcm) }));
    });
    /** The samples are changed in place. */
    const hear = (samples: Float32Array) => {
      if (micGain !== 1) {
        for (let i = 0; i < samples.length; i++) {
          const v = samples[i]! * micGain;
          samples[i] = v > 1 ? 1 : v < -1 ? -1 : v;
        }
      }
      const level = muted ? 0 : rms(samples);
      micLevel = toLevel(level);
      player.hear(level);
      push(samples);
    };
    source = context.createMediaStreamSource(microphone);
    if (context.audioWorklet) {
      const url = URL.createObjectURL(new Blob([CAPTURE_WORKLET], { type: "text/javascript" }));
      workletUrl = url;
      try {
        await context.audioWorklet.addModule(url);
        if (ended) return;
        const node = new AudioWorkletNode(context, "kame-capture");
        node.port.onmessage = (e: MessageEvent<Float32Array>) => hear(e.data);
        captureNode = node;
      } catch {
        URL.revokeObjectURL(url);
        workletUrl = undefined;
      }
    }
    if (ended) return;
    if (!captureNode) {
      const node = context.createScriptProcessor(2048, Math.min(32, Math.max(1, source.channelCount || 1)), 1);
      node.onaudioprocess = (e) => {
        const { inputBuffer } = e;
        const channels = Array.from({ length: inputBuffer.numberOfChannels }, (_, i) => inputBuffer.getChannelData(i));
        const mixed = mixChannels(channels);
        // The browser's own buffer is not to be written to.
        hear(channels.length === 1 ? mixed.slice() : mixed);
      };
      captureNode = node;
    }
    sinkGain = context.createGain();
    sinkGain.gain.value = 0;
    source.connect(captureNode);
    // It only runs while it leads to the speaker.
    captureNode.connect(sinkGain);
    sinkGain.connect(context.destination);
    resumeAudio(context);
  };

  /** The connection is lost: resumes a call that had begun, else ends it. */
  const drop = (reason: string, recording: AudioContext, microphone: MediaStream) => {
    attempt += 1;
    clearTimeout(connectTimer);
    socketReady = false;
    const delay = RECONNECT_DELAYS_MS[retries];
    if (!everReady || delay === undefined) return fail(reason);
    retries += 1;
    if (endShare) {
      lostShare = true;
      stopSharing();
    }
    onReconnecting(true);
    retryTimer = setTimeout(() => void connect(recording, microphone), delay);
  };

  const connect = async (recording: AudioContext, microphone: MediaStream) => {
    if (ended) return;
    const id = ++attempt;
    const stale = () => ended || id !== attempt;
    let ws: WebSocket | undefined;
    const arm = () => {
      connectTimer = setTimeout(() => {
        // Without a code: this is not the user hanging up.
        ws?.close();
        drop(everReady ? DISCONNECTED : UNREACHABLE, recording, microphone);
      }, CONNECT_TIMEOUT_MS);
    };
    // A reconnect has this long to be `ready`, finding the server included.
    if (everReady) arm();
    let socketUrl = "";
    try {
      socketUrl = await liveVoiceUrl(params, getPreferences().liveCallServer);
      if (stale()) return;
      ws = new WebSocket(socketUrl);
    } catch (e) {
      if (!stale()) drop((e as Error).message, recording, microphone);
      return;
    }
    socket = ws;
    // The first `ready` may take longer; only the handshake is limited.
    if (!everReady) {
      arm();
      ws.onopen = () => {
        if (!stale()) clearTimeout(connectTimer);
      };
    }
    /** Why it closes, if it does so right after. */
    let problem = "";
    ws.onmessage = (frame) => {
      if (stale()) return;
      const event = JSON.parse(frame.data as string) as LiveEvent;
      if (event.type === "ended") {
        end();
        onEnd();
        return;
      }
      problem = event.type === "error" ? event.message : "";
      if (event.type === "audio") player.play(decodePcm(event.data), event.sample_rate);
      else if (event.type === "speech") player.playFile(event.data);
      else if (event.type === "interrupted") player.stop();
      else if (event.type === "music") {
        if (event.action === "play" && event.track_id && socketUrl) {
          const parsed = new URL(socketUrl);
          parsed.protocol = parsed.protocol === "wss:" ? "https:" : "http:";
          const token = parsed.searchParams.get("token") ?? "";
          const streamUrl = new URL(
            `${parsed.origin}/api/v1/voice/live/music/${encodeURIComponent(event.track_id)}/stream`,
          );
          if (token) streamUrl.searchParams.set("token", token);
          streamUrl.searchParams.set("format", "pcm");
          player.playMusic(streamUrl.toString(), event.title);
        } else if (event.action === "pause") player.pauseMusic();
        else if (event.action === "resume") player.resumeMusic();
        else if (event.action === "stop") player.stopMusic();
        else if (event.action === "volume" && typeof event.volume === "number") {
          player.setMusicVolume(event.volume);
        }
      }
      else if (event.type === "screen_stream") {
        if (event.active) startSharing();
        else stopSharing();
      }
      else if (event.type === "ready" && !socketReady) {
        clearTimeout(connectTimer);
        socketReady = true;
        retries = 0;
        if (!everReady) {
          everReady = true;
          capture(recording, microphone).catch(() => fail("마이크 소리를 처리하지 못했습니다."));
        } else {
          if (lostShare) tellNotSharing();
          lostShare = false;
          onReconnecting(false);
        }
      }
      onEvent(event);
    };
    ws.onclose = (e) => {
      if (stale()) return;
      if (problem) return fail(problem);
      drop(e.reason || (everReady ? DISCONNECTED : UNREACHABLE), recording, microphone);
    };
  };

  const run = async () => {
    const { speakerDeviceId, overlayAvatar, overlayAvatarKind } = getPreferences();
    const sink = output as AudioContext & { setSinkId?: (id: string) => Promise<void> };
    // The system's speaker takes over while the chosen one is unplugged.
    if (speakerDeviceId) void sink.setSinkId?.(speakerDeviceId).catch(() => {});

    // Before the server, as a call that nobody can speak in should not cost anything.
    const [microphone, expressions] = await Promise.all([
      openMicrophone(),
      overlayAvatarKind === "live2d" && overlayAvatar
        ? loadLive2DExpressions(overlayAvatar)
        : Promise.resolve<string[]>([]),
    ]);
    if (ended) return microphone.getTracks().forEach((track) => track.stop());
    stream = microphone;
    applyMute();
    const recording = new AudioContext();
    input = recording;
    for (const audio of [recording, output]) {
      audio.addEventListener("statechange", () => {
        if (!ended) resumeAudio(audio);
      });
      resumeAudio(audio);
    }
    microphone.getAudioTracks().forEach((track) => {
      track.onended = () => fail("마이크 연결이 끊어져 통화를 마쳤습니다.");
    });

    params = {
      ...params,
      ...(expressions.length > 0 && { expressions }),
      ...(overlayAvatar && { avatarKind: overlayAvatarKind || "image" }),
    };
    await connect(recording, microphone);
  };
  run().catch((e: Error) => fail(e.message));

  return {
    end,
    stopScreenShare: () => {
      stopSharing();
      tellNotSharing();
    },
    mute: (next) => {
      muted = next;
      applyMute();
    },
    setMicVolume: (volume) => {
      micGain = volume;
    },
    setVoiceVolume: (volume) => {
      player.setVolume(volume);
    },
    sendInteraction: (kind) => {
      if (socketReady && socket?.readyState === WebSocket.OPEN) socket.send(JSON.stringify({ type: "avatar_interaction", kind }));
    },
    levels: () => ({ mic: muted ? 0 : micLevel, ai: player.level() }),
    sendText: (text, attachments) => {
      if (!socketReady || !socket || socket.readyState !== WebSocket.OPEN) return false;
      const images = attachments?.filter((a) => a.kind === "image") ?? [];
      for (const img of images) {
        socket.send(
          JSON.stringify({
            type: "image",
            mime_type: img.mimeType,
            data: img.data,
            name: img.name,
          }),
        );
      }
      const notes = (attachments ?? [])
        .filter((a) => a.kind !== "image")
        .map((a) => (a.kind === "text" ? `[첨부 파일: ${a.name}]\n${a.data}` : `[첨부 파일: ${a.name} (${a.mimeType || "binary"}, ${a.size} bytes)]`));
      const combined = [text, ...notes].map((s) => s.trim()).filter(Boolean).join("\n\n");
      if (combined) {
        socket.send(JSON.stringify({ type: "text", text: combined }));
      } else if (images.length === 0) {
        return false;
      }
      return true;
    },
  };
}

/** A phone call with a speech-to-speech AI. Once per window, like `useVoice`. */
export function useLiveVoice(context?: LiveVoiceContextParams) {
  const contextRef = useRef(context);
  contextRef.current = context;
  const { micVolume, liveVoiceVolume } = usePreferences();
  const [status, setStatus] = useState<LiveStatus>("idle");
  /** `status` is "connecting" again after the connection of a live call was lost. */
  const [reconnecting, setReconnecting] = useState(false);
  const [muted, setMuted] = useState(false);
  const [backend, setBackend] = useState<LiveBackend | null>(null);
  /** All of the current call, kept until the next one starts. */
  const [log, setLog] = useState<CallLine[]>([]);
  /** The last lines said, for a glance. */
  const transcript = useMemo(
    () =>
      log
        .filter((line) => line.kind === "transcript")
        .slice(-2)
        .map((line) => ({ role: line.role, text: line.text }) as TranscriptLine),
    [log],
  );
  const [tools, setTools] = useState<string[]>([]);
  const toolStatus = toolText(tools);
  const [error, setError] = useState("");
  const [expression, setExpression] = useState<AvatarExpression | null>(null);
  const exprSeq = useRef(0);
  const [screenSharing, setScreenSharing] = useState(false);
  /** What the user says is being written to a note on the server. */
  const [noteRecording, setNoteRecording] = useState(false);
  /** The project or node the note is for, if that is known yet. */
  const [noteTarget, setNoteTarget] = useState<string | null>(null);
  /** Files that came in since the live box was last looked at; they outlive the call. */
  const [unreadFiles, setUnreadFiles] = useState(0);
  const [latestFile, setLatestFile] = useState<LiveFileItem | null>(null);
  const clearUnreadFiles = useCallback(() => setUnreadFiles(0), []);
  const call = useRef<Call | null>(null);

  const clearNote = useCallback(() => {
    setNoteRecording(false);
    setNoteTarget(null);
  }, []);

  const stop = useCallback(() => {
    call.current?.end();
    call.current = null;
    setStatus("idle");
    setReconnecting(false);
    setTools([]);
    setError("");
    setExpression(null);
    clearNote();
  }, [clearNote]);

  const start = useCallback((wanted: LiveBackend) => {
    if (call.current) return;
    setStatus("connecting");
    setReconnecting(false);
    setMuted(false);
    setBackend(wanted);
    setLog([]);
    setTools([]);
    setError("");
    setExpression(null);
    clearNote();
    const onFail = (message: string) => {
      call.current = null;
      setStatus("error");
      setReconnecting(false);
      setTools([]);
      setError(message);
      setExpression(null);
      clearNote();
    };
    try {
      call.current = openCall({
        context: contextRef.current,
        onScreenShare: (active, error) => {
          setScreenSharing(active);
          if (error) setError(error);
        },
        onMusicError: (message) => setError(message),
        onEnd: () => {
          call.current = null;
          setStatus("idle");
          setReconnecting(false);
          setTools([]);
          setError("");
          setExpression(null);
          clearNote();
        },
        onFail,
        onReconnecting: (lost) => {
          setReconnecting(lost);
          setError("");
          if (lost) {
            setStatus("connecting");
            // Their results may never arrive.
            setTools([]);
          }
        },
        onEvent: (event) => {
          switch (event.type) {
            case "ready":
              if (isLiveBackend(event.backend)) setBackend(event.backend);
              setStatus("live");
              // The server says so right after if one is still being recorded.
              clearNote();
              break;
            case "transcript":
              setLog((lines) => [...lines, { kind: "transcript", role: event.role, text: event.text }]);
              setError("");
              break;
            case "tool_status":
              setTools((running) => trackTools(running, event.name, event.status === "done"));
              setLog((lines) => [
                ...lines,
                event.status === "done"
                  ? { kind: "tool", role: "result", tool_name: event.name, text: event.summary ?? "" }
                  : { kind: "tool", role: "call", tool_name: event.name, text: "실행 중…" },
              ]);
              break;
            case "expression":
              exprSeq.current += 1;
              setExpression({ name: event.expression, seq: exprSeq.current });
              break;
            case "note_recording":
              setNoteRecording(event.active);
              setNoteTarget(event.active ? (event.target ?? null) : null);
              break;
            case "file_added":
              setLatestFile(event.file);
              setUnreadFiles((count) => count + 1);
              break;
            case "error":
              setError(event.message);
              break;
          }
        },
      });
    } catch (e) {
      onFail((e as Error).message);
    }
  }, [clearNote]);

  const toggleMute = useCallback(() => {
    setMuted(!muted);
    call.current?.mute(!muted);
  }, [muted]);

  const stopScreenShare = useCallback(() => call.current?.stopScreenShare(), []);

  const sendInteraction = useCallback((kind: AvatarInteraction) => call.current?.sendInteraction(kind), []);

  /** Read for every frame of the meter; as a state it would render the whole window each time. */
  const levels = useCallback(() => call.current?.levels() ?? SILENT, []);
  /** The louder of both sides, from 0 to 1. */
  const level = useCallback(() => {
    const { mic, ai } = levels();
    return Math.max(mic, ai);
  }, [levels]);

  const sendText = useCallback((text: string, attachments?: OverlayAttachment[]): boolean => {
    const trimmed = text.trim();
    const list = attachments ?? [];
    if ((!trimmed && list.length === 0) || !call.current?.sendText(trimmed, list)) return false;
    const summary =
      list.length > 0
        ? [trimmed, ...list.map((a) => `[첨부: ${a.name}]`)].filter(Boolean).join(" ")
        : trimmed;
    setLog((lines) => [...lines, { kind: "transcript", role: "user", text: summary }]);
    return true;
  }, []);

  /** Shows a file of the live box to the AI: the picture itself, or a message about the file. */
  const sendLiveFile = useCallback(
    (file: LiveFileItem, opts: { text?: string | null; imageBase64?: string; mimeType?: string } = {}): boolean => {
      if (opts.imageBase64) {
        const sent = call.current?.sendText(liveFileNotice(file, "이미지를 함께 보냈습니다."), [
          {
            kind: "image",
            name: file.name,
            mimeType: opts.mimeType ?? file.mime_type,
            data: opts.imageBase64,
            size: file.size_bytes,
          },
        ]);
        if (!sent) return false;
        setLog((lines) => [...lines, { kind: "transcript", role: "user", text: `[첨부: ${file.name}]` }]);
        return true;
      }
      if (!call.current?.sendText(liveFileNotice(file, opts.text))) return false;
      // The whole text would bury the talk.
      setLog((lines) => [...lines, { kind: "transcript", role: "user", text: `[첨부: ${file.name}]` }]);
      return true;
    },
    [],
  );

  useEffect(() => {
    call.current?.setMicVolume(micVolume);
  }, [micVolume]);

  useEffect(() => {
    call.current?.setVoiceVolume(liveVoiceVolume);
  }, [liveVoiceVolume]);

  useEffect(
    () => () => {
      call.current?.end();
      call.current = null;
    },
    [],
  );

  const active = status === "connecting" || status === "live";
  useEffect(() => {
    setLiveCallActive(active);
    return () => setLiveCallActive(false);
  }, [active]);
  return useMemo(
    () => ({ status, reconnecting, active, muted, backend, transcript, log, toolStatus, error, expression, level, levels, start, stop, toggleMute, sendText, sendInteraction, screenSharing, stopScreenShare, noteRecording, noteTarget, unreadFiles, latestFile, clearUnreadFiles, sendLiveFile }),
    [status, reconnecting, active, muted, backend, transcript, log, toolStatus, error, expression, level, levels, start, stop, toggleMute, sendText, sendInteraction, screenSharing, stopScreenShare, noteRecording, noteTarget, unreadFiles, latestFile, clearUnreadFiles, sendLiveFile],
  );
}

export type LiveVoice = ReturnType<typeof useLiveVoice>;

export const LiveVoiceContext = createContext<LiveVoice | null>(null);

export function useLiveVoiceContext(): LiveVoice {
  const live = useContext(LiveVoiceContext);
  if (!live) throw new Error("LiveVoiceContext is missing");
  return live;
}
