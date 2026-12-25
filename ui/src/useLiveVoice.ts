import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { liveVoiceUrl, type LiveVoiceContextParams } from "./api";
import {
  decodeFile,
  decodePcm,
  encodePcm,
  inOrder,
  isLiveBackend,
  MIC_RATE,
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
import { shareScreen } from "./screenShare";
import type { AvatarInteraction, OverlayAttachment } from "./overlayProtocol";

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
  /** The server ended the call cleanly. */
  onEnd: () => void;
  /** The call is over without the user having ended it. */
  onFail: (message: string) => void;
}

const openMicrophone = async () => {
  if (!navigator.mediaDevices) throw new Error("이 환경에서는 마이크를 사용할 수 없습니다.");
  const { micDeviceId, micEchoCancellation } = getPreferences();
  return navigator.mediaDevices
    .getUserMedia({
      audio: {
        // Otherwise the AI hears itself and interrupts its own answer; disabling avoids OS call-mode ducking.
        echoCancellation: micEchoCancellation,
        noiseSuppression: true,
        autoGainControl: true,
        // The system's microphone takes over while the chosen one is unplugged.
        ...(micDeviceId && { deviceId: { ideal: micDeviceId } }),
      },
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
function createPlayer(context: AudioContext, initialVolume: number) {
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
    source.onended = () => sources.delete(source);
    sources.add(source);
    if (nextPlayTime < context.currentTime) nextPlayTime = context.currentTime + LEAD_S;
    source.start(nextPlayTime);
    nextPlayTime += buffer.duration;
  };
  const files = inOrder(schedule);
  return {
    play(samples: Float32Array<ArrayBuffer>, rate: number) {
      if (samples.length === 0) return;
      const buffer = context.createBuffer(1, samples.length, rate);
      buffer.copyToChannel(samples, 0);
      schedule(buffer);
    },
    /** A whole audio file, such as what TTS made. */
    playFile(data: string) {
      files.push(async () => context.decodeAudioData(decodeFile(data)));
    },
    setVolume(volume: number) {
      gain.gain.value = volume;
    },
    /** Barge-in: silence at once. */
    stop() {
      files.reset();
      for (const source of sources) {
        source.onended = null;
        source.stop();
        source.disconnect();
      }
      sources.clear();
      nextPlayTime = 0;
    },
    level() {
      if (sources.size === 0) return 0;
      analyser.getFloatTimeDomainData(window);
      return toLevel(rms(window));
    },
  };
}

/** Call it from a click: browsers keep audio that starts by itself silent. */
function openCall({ context, onEvent, onScreenShare, onEnd, onFail }: Handlers): Call {
  // At the rate of the answers, so that no piece is resampled on its own, which would click.
  const output = new AudioContext({ sampleRate: VOICE_RATE });
  // At the rate of the device: not every browser resamples a microphone.
  const input = new AudioContext();
  void output.resume();
  void input.resume();
  const initialPrefs = getPreferences();
  const player = createPlayer(output, initialPrefs.liveVoiceVolume);

  let stream: MediaStream | undefined;
  let socket: WebSocket | undefined;
  let processor: ScriptProcessorNode | undefined;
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
  const startSharing = (ws: WebSocket) => {
    if (endShare) return;
    onScreenShare(true);
    endShare = shareScreen({
      ready: () => ws.readyState === WebSocket.OPEN && ws.bufferedAmount <= MAX_WAITING,
      send: (frame) => ws.send(JSON.stringify({ type: "video_frame", ...frame })),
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
    stopSharing();
    if (processor) processor.onaudioprocess = null;
    stream?.getTracks().forEach((track) => track.stop());
    player.stop();
    socket?.close();
    void input.close();
    void output.close();
  };
  const fail = (message: string) => {
    if (ended) return;
    end();
    onFail(message);
  };
  // Silence still goes out, so the AI can tell that the user has finished.
  const applyMute = () => stream?.getAudioTracks().forEach((track) => (track.enabled = !muted));

  const capture = (microphone: MediaStream, ws: WebSocket) => {
    const push = pcmChunker(input.sampleRate, MIC_RATE, CHUNK, (pcm) => {
      if (ws.readyState !== WebSocket.OPEN || ws.bufferedAmount > MAX_WAITING) return;
      ws.send(JSON.stringify({ type: "audio", data: encodePcm(pcm) }));
    });
    // Deprecated, but an AudioWorklet needs a script file of its own next to the
    // bundle, and the work is too little to be worth one.
    let scaled = new Float32Array(2048);
    processor = input.createScriptProcessor(2048, 1, 1);
    processor.onaudioprocess = (e) => {
      const samples = e.inputBuffer.getChannelData(0);
      let frame: Float32Array = samples;
      if (micGain !== 1) {
        if (scaled.length !== samples.length) scaled = new Float32Array(samples.length);
        for (let i = 0; i < samples.length; i++) {
          const v = samples[i]! * micGain;
          scaled[i] = v > 1 ? 1 : v < -1 ? -1 : v;
        }
        frame = scaled;
      }
      micLevel = toLevel(rms(frame));
      push(frame);
    };
    input.createMediaStreamSource(microphone).connect(processor);
    // It only runs while connected; its output stays silent.
    processor.connect(input.destination);
  };

  const run = async () => {
    const { speakerDeviceId, overlayAvatar, overlayAvatarKind } = getPreferences();
    const sink = output as AudioContext & { setSinkId?: (id: string) => Promise<void> };
    // The system's speaker takes over while the chosen one is unplugged.
    if (speakerDeviceId) void sink.setSinkId?.(speakerDeviceId).catch(() => {});

    // First, as a call that nobody can speak in should not cost anything.
    const [microphone, expressions] = await Promise.all([
      openMicrophone(),
      overlayAvatarKind === "live2d" && overlayAvatar
        ? loadLive2DExpressions(overlayAvatar)
        : Promise.resolve<string[]>([]),
    ]);
    if (ended) return microphone.getTracks().forEach((track) => track.stop());
    stream = microphone;
    applyMute();
    microphone.getAudioTracks().forEach((track) => {
      track.onended = () => fail("마이크 연결이 끊어져 통화를 마쳤습니다.");
    });

    const url = await liveVoiceUrl({
      ...context,
      ...(expressions.length > 0 && { expressions }),
      ...(overlayAvatar && { avatarKind: overlayAvatarKind || "image" }),
    });
    if (ended) return;
    const ws = new WebSocket(url);
    socket = ws;
    let ready = false;
    /** Why it closes, if it does so right after. */
    let problem = "";
    ws.onmessage = (frame) => {
      if (ended) return;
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
      else if (event.type === "screen_stream") {
        if (event.active) startSharing(ws);
        else stopSharing();
      }
      else if (event.type === "ready" && !ready) {
        ready = true;
        capture(microphone, ws);
      }
      onEvent(event);
    };
    ws.onclose = (e) =>
      fail(
        problem ||
          e.reason ||
          (ready
            ? "라이브 통화 연결이 끊어졌습니다."
            : "라이브 통화에 연결하지 못했습니다. 서버가 실시간 통화를 지원하는 버전인지 확인하세요."),
      );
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
      if (socket?.readyState === WebSocket.OPEN) socket.send(JSON.stringify({ type: "avatar_interaction", kind }));
    },
    levels: () => ({ mic: muted ? 0 : micLevel, ai: player.level() }),
    sendText: (text, attachments) => {
      if (!socket || socket.readyState !== WebSocket.OPEN) return false;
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
  const call = useRef<Call | null>(null);

  const stop = useCallback(() => {
    call.current?.end();
    call.current = null;
    setStatus("idle");
    setTools([]);
    setError("");
    setExpression(null);
  }, []);

  const start = useCallback((wanted: LiveBackend) => {
    if (call.current) return;
    setStatus("connecting");
    setMuted(false);
    setBackend(wanted);
    setLog([]);
    setTools([]);
    setError("");
    setExpression(null);
    const onFail = (message: string) => {
      call.current = null;
      setStatus("error");
      setTools([]);
      setError(message);
      setExpression(null);
    };
    try {
      call.current = openCall({
        context: contextRef.current,
        onScreenShare: (active, error) => {
          setScreenSharing(active);
          if (error) setError(error);
        },
        onEnd: () => {
          call.current = null;
          setStatus("idle");
          setTools([]);
          setError("");
          setExpression(null);
        },
        onFail,
        onEvent: (event) => {
          switch (event.type) {
            case "ready":
              if (isLiveBackend(event.backend)) setBackend(event.backend);
              setStatus("live");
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
            case "error":
              setError(event.message);
              break;
          }
        },
      });
    } catch (e) {
      onFail((e as Error).message);
    }
  }, []);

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
  return useMemo(
    () => ({ status, active, muted, backend, transcript, log, toolStatus, error, expression, level, levels, start, stop, toggleMute, sendText, sendInteraction, screenSharing, stopScreenShare }),
    [status, active, muted, backend, transcript, log, toolStatus, error, expression, level, levels, start, stop, toggleMute, sendText, sendInteraction, screenSharing, stopScreenShare],
  );
}

export type LiveVoice = ReturnType<typeof useLiveVoice>;

export const LiveVoiceContext = createContext<LiveVoice | null>(null);

export function useLiveVoiceContext(): LiveVoice {
  const live = useContext(LiveVoiceContext);
  if (!live) throw new Error("LiveVoiceContext is missing");
  return live;
}
