import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { liveVoiceUrl, type LiveVoiceContextParams, type MusicServer } from "./api";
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
import { createMusicPlayer, releaseSource } from "./musicPlayer";
import { getPreferences, setPreferences, usePreferences, type MusicDuckingMode } from "./preferences";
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

export interface LiveMusicState {
  trackId: string;
  title: string;
  channel: string | null;
  url: string | null;
  paused: boolean;
  playlistId: string | null;
  playlistName: string | null;
  queueIndex: number | null;
  queueLen: number | null;
}

type MusicCommand =
  | { action: "pause" | "resume" | "stop" | "next" }
  | { action: "play_playlist"; playlist_id: string; shuffle: boolean }
  | { action: "ended"; track_id: string };

interface Call {
  musicCommand: (command: MusicCommand) => void;
  setMusicVolume: (volume: number) => void;
  setDucking: (mode: MusicDuckingMode) => void;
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
  onMusic: (music: LiveMusicState | null) => void;
  onServer: (server: MusicServer | undefined) => void;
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

/** Plays the pieces of an answer one right after the other. */
function createPlayer(context: AudioContext, initialVolume: number, onSpeaking: (active: boolean) => void) {
  const gain = context.createGain();
  gain.gain.value = initialVolume;
  const analyser = context.createAnalyser();
  analyser.fftSize = 1024;
  gain.connect(analyser);
  analyser.connect(context.destination);
  const window = new Float32Array(analyser.fftSize);
  const sources = new Set<AudioBufferSourceNode>();
  let nextPlayTime = 0;

  const schedule = (buffer: AudioBuffer) => {
    const source = context.createBufferSource();
    source.buffer = buffer;
    source.connect(gain);
    source.onended = () => {
      sources.delete(source);
      releaseSource(source);
      onSpeaking(sources.size > 0);
    };
    sources.add(source);
    onSpeaking(true);
    if (nextPlayTime < context.currentTime) nextPlayTime = context.currentTime + LEAD_S;
    source.start(nextPlayTime);
    nextPlayTime += buffer.duration;
  };
  const files = inOrder(schedule);
  return {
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
    setVolume(volume: number) {
      gain.gain.value = volume;
    },
    /** Barge-in: silence AI voice at once while keeping music playing. */
    stop() {
      files.reset();
      for (const source of sources) {
        try {
          source.stop();
        } catch {}
        releaseSource(source);
      }
      sources.clear();
      nextPlayTime = 0;
      onSpeaking(false);
    },
    level() {
      if (sources.size === 0) return 0;
      analyser.getFloatTimeDomainData(window);
      return toLevel(rms(window));
    },
  };
}

/** Call it from a click: browsers keep audio that starts by itself silent. */
function openCall({ context, onEvent, onScreenShare, onMusic, onServer, onMusicError, onEnd, onReconnecting, onFail }: Handlers): Call {
  // At the rate of the answers, so that no piece is resampled on its own, which would click.
  let output: AudioContext;
  try {
    output = new AudioContext({ sampleRate: VOICE_RATE });
  } catch {
    output = new AudioContext();
  }
  resumeAudio(output);
  const initialPrefs = getPreferences();

  let stream: MediaStream | undefined;
  let socket: WebSocket | undefined;
  /** The server has said `ready` on the current socket. */
  let socketReady = false;
  let currentMusic: LiveMusicState | null = null;
  const showMusic = (state: LiveMusicState | null) => {
    currentMusic = state;
    onMusic(state);
  };
  const sendMusic = (command: MusicCommand) => {
    if (socketReady && socket?.readyState === WebSocket.OPEN) {
      socket.send(JSON.stringify({ type: "music", ...command }));
    }
  };
  const music = createMusicPlayer({
    speakerDeviceId: initialPrefs.speakerDeviceId,
    volume: initialPrefs.liveMusicVolume,
    onEnded(trackId) {
      showMusic(null);
      sendMusic({ action: "ended", track_id: trackId });
    },
    onError(message) {
      showMusic(null);
      onMusicError?.(message);
    },
  });
  const controlMusic = (action: "pause" | "resume" | "stop") => {
    music[action]();
    if (currentMusic) showMusic(action === "stop" ? null : { ...currentMusic, paused: action === "pause" });
  };
  let mode = initialPrefs.liveMusicDucking;
  let detectSpeech = musicDucker(mode);
  let aiSpeaking = false;
  let userSpeaking = false;
  const updateDucking = () => music.setDucked(mode !== "off" && (aiSpeaking || userSpeaking));
  const player = createPlayer(output, initialPrefs.liveVoiceVolume, (speaking) => {
    aiSpeaking = speaking;
    updateDucking();
  });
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
    player.stop();
    music.close();
    showMusic(null);
    onServer(undefined);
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
      userSpeaking = detectSpeech(level, context.currentTime, samples, context.sampleRate);
      updateDucking();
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
    const parsed = new URL(socketUrl);
    parsed.protocol = parsed.protocol === "wss:" ? "https:" : "http:";
    const server = { url: parsed.origin, token: parsed.searchParams.get("token") ?? "" };
    onServer(server);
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
        if (event.action === "play" && event.track_id) {
          const streamUrl = new URL(
            `${server.url}/api/v1/voice/live/music/${encodeURIComponent(event.track_id)}/stream`,
          );
          if (server.token) streamUrl.searchParams.set("token", server.token);
          streamUrl.searchParams.set("format", "pcm");
          const title = event.title || "음악";
          showMusic({
            trackId: event.track_id, title, channel: event.channel ?? null, url: event.url ?? null, paused: false,
            playlistId: event.playlist_id ?? null, playlistName: event.playlist_name ?? null,
            queueIndex: event.queue_index ?? null, queueLen: event.queue_len ?? null,
          });
          music.play(streamUrl.toString(), event.track_id, title);
        } else if (event.action === "volume") {
          if (typeof event.volume === "number") {
            music.setVolume(event.volume);
            setPreferences({ liveMusicVolume: event.volume });
          }
        } else if (event.action === "pause" || event.action === "resume" || event.action === "stop") {
          controlMusic(event.action);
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
    musicCommand(command) {
      const { action } = command;
      if (action === "pause" || action === "resume" || action === "stop") controlMusic(action);
      sendMusic(command);
    },
    setMusicVolume: music.setVolume,
    setDucking(next) {
      if (next === mode) return;
      mode = next;
      detectSpeech = musicDucker(mode);
      userSpeaking = false;
      updateDucking();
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
  const { micVolume, liveVoiceVolume, liveMusicVolume, liveMusicDucking } = usePreferences();
  const [music, setMusic] = useState<LiveMusicState | null>(null);
  const [musicServer, setMusicServer] = useState<MusicServer>();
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
        onMusic: setMusic,
        onServer: setMusicServer,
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

  const musicControls = useMemo(() => ({
    pauseMusic: () => call.current?.musicCommand({ action: "pause" }),
    resumeMusic: () => call.current?.musicCommand({ action: "resume" }),
    stopMusic: () => call.current?.musicCommand({ action: "stop" }),
    nextMusic: () => call.current?.musicCommand({ action: "next" }),
    playPlaylist: (playlistId: string, shuffle = false) =>
      call.current?.musicCommand({ action: "play_playlist", playlist_id: playlistId, shuffle }),
  }), []);

  useEffect(() => {
    call.current?.setMusicVolume(liveMusicVolume);
  }, [liveMusicVolume]);

  useEffect(() => {
    call.current?.setDucking(liveMusicDucking);
  }, [liveMusicDucking]);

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
    () => ({ music, musicServer, ...musicControls, status, reconnecting, active, muted, backend, transcript, log, toolStatus, error, expression, level, levels, start, stop, toggleMute, sendText, sendInteraction, screenSharing, stopScreenShare, noteRecording, noteTarget, unreadFiles, latestFile, clearUnreadFiles, sendLiveFile }),
    [music, musicServer, musicControls, status, reconnecting, active, muted, backend, transcript, log, toolStatus, error, expression, level, levels, start, stop, toggleMute, sendText, sendInteraction, screenSharing, stopScreenShare, noteRecording, noteTarget, unreadFiles, latestFile, clearUnreadFiles, sendLiveFile],
  );
}

export type LiveVoice = ReturnType<typeof useLiveVoice>;

export const LiveVoiceContext = createContext<LiveVoice | null>(null);

export function useLiveVoiceContext(): LiveVoice {
  const live = useContext(LiveVoiceContext);
  if (!live) throw new Error("LiveVoiceContext is missing");
  return live;
}
