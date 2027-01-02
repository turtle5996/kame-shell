import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { api, onEvent, readBase64 } from "./api";
import { micConstraints } from "./liveAudio";
import { getPreferences } from "./preferences";
import type { Message, VoiceMode, VoiceSettings } from "./types";
import { SentenceBuffer, SpeechQueue, type Utterance } from "./voiceStream";
import { DEFAULT_RATE, speechRate } from "./voices";

/** A message input that takes what was said. */
export interface VoiceTarget {
  element: () => HTMLElement | null;
  /**
   * `now` sends it right away instead of leaving it in the input. Gives the
   * reply to come, or null when it was not sent after all.
   */
  hear: (text: string, now: boolean) => Promise<Message | null> | null;
}

/** A hands-free conversation that goes on by itself, turn after turn. */
interface Loop {
  target: VoiceTarget;
  /** The reply that is being waited for. */
  turn: Promise<Message | null> | null;
  /** The pause before listening again. */
  timer?: number;
  /** Recordings in a row that ended at once without a word. */
  duds: number;
}

/** A reply that is still being written. */
interface Reply {
  sessionId: string;
  /** All of it so far. */
  raw: string;
  buffer: SentenceBuffer;
  /** Sentences that may not be said yet, such as while the user is talking. */
  held: string[];
  /** Once it is being read out. */
  speech?: SpeechQueue;
}

const newReply = (sessionId: string): Reply => ({ sessionId, raw: "", buffer: new SentenceBuffer(), held: [] });

type Phase = "idle" | "listening" | "transcribing";

/** One recording, from the open microphone to its text. */
interface Capture {
  /** Empty when nothing was said. */
  text: Promise<string>;
  /** Ends the recording and turns it into text. */
  stop: () => void;
  /** Throws the recording away. */
  cancel: () => void;
}

const KEY = "kame.voiceSettings";
const DEFAULTS: VoiceSettings = {
  stt_backend: "browser",
  tts_backend: "browser",
  voice_mode: "off",
  auto_speak_reply: false,
  language: "ko",
  voice_id: null,
  speech_rate: DEFAULT_RATE,
  custom_tts_url: null,
  custom_tts_cmd: null,
};

/** Silence that ends a hands-free recording once something was said. */
const SILENCE_MS = 550;
/** A hands-free recording in which nobody speaks gives up after this. */
const NOTHING_MS = 10_000;
/** Loudness (RMS, 0 to 1) that counts as speech. */
const SPEECH_LEVEL = 0.015;
/** Between the end of a reply and listening again, so that its echo is not heard. */
const ECHO_GAP_MS = 220;
/** A recording without a word that ends sooner than this did not work at all. */
const DUD_MS = 1_000;
const MAX_DUDS = 3;
/** How long the last events of a reply may take once its request has ended. */
const LATE_MS = 3_000;

/** What the server said last, for while it cannot be reached. */
function load(): VoiceSettings {
  try {
    return { ...DEFAULTS, ...(JSON.parse(localStorage.getItem(KEY) ?? "{}") as Partial<VoiceSettings>) };
  } catch {
    return DEFAULTS;
  }
}

const localeOf = (language: string) =>
  language === "ko" ? "ko-KR" : language === "en" ? "en-US" : navigator.language;

interface Recognition {
  lang: string;
  continuous: boolean;
  interimResults: boolean;
  onresult: ((e: { results: ArrayLike<ArrayLike<{ transcript: string }>> }) => void) | null;
  onerror: ((e: { error: string }) => void) | null;
  onend: (() => void) | null;
  start: () => void;
  stop: () => void;
  abort: () => void;
}

const NOT_ALLOWED = "마이크를 사용할 수 없습니다. 시스템 설정에서 마이크와 음성 인식 권한을 허용하세요.";

/** Speech recognition of the browser itself. */
export function recognize(language: string, handsFree: boolean, onInterim: (text: string) => void): Capture {
  const { SpeechRecognition, webkitSpeechRecognition } = window as unknown as Record<
    string,
    (new () => Recognition) | undefined
  >;
  const Engine = SpeechRecognition ?? webkitSpeechRecognition;
  if (!Engine) {
    throw new Error("이 창은 내장 음성 인식을 지원하지 않습니다. 음성 설정에서 다른 인식 방식을 선택하세요.");
  }
  const engine = new Engine();
  engine.lang = localeOf(language);
  engine.continuous = true;
  engine.interimResults = true;

  let heard = "";
  let timer: number | undefined;
  let finish!: (text: string) => void;
  let fail!: (error: Error) => void;
  const text = new Promise<string>((resolve, reject) => {
    finish = resolve;
    fail = reject;
  });
  let stopping = false;
  const stop = () => {
    stopping = true;
    clearTimeout(timer);
    // Some engines never report the end.
    timer = window.setTimeout(() => finish(heard.trim()), 2_000);
    engine.stop();
  };
  // The engine holds the microphone, and WebKit may mute a second capture of it,
  // so the words it reports are what tells speech from silence here.
  const wait = (ms: number) => {
    if (!handsFree) return;
    clearTimeout(timer);
    timer = window.setTimeout(stop, ms);
  };
  engine.onresult = (e) => {
    heard = Array.from(e.results, (result) => result[0]?.transcript ?? "").join(" ").replace(/\s+/g, " ");
    onInterim(heard.trim());
    if (!stopping) wait(SILENCE_MS);
  };
  engine.onerror = ({ error }) => {
    if (error === "aborted" || error === "no-speech") return; // `onend` follows
    clearTimeout(timer);
    fail(
      new Error(
        error === "not-allowed" || error === "service-not-allowed" || error === "audio-capture"
          ? NOT_ALLOWED
          : `음성을 인식하지 못했습니다 (${error}).`,
      ),
    );
  };
  engine.onend = () => {
    clearTimeout(timer);
    finish(heard.trim());
  };
  engine.start();
  wait(NOTHING_MS);
  return {
    text,
    stop,
    cancel: () => {
      stopping = true;
      clearTimeout(timer);
      engine.abort();
      finish("");
    },
  };
}

/** Calls `onEnd` once the speaker has finished, or never started (`spoke` is false). */
function watchSilence(stream: MediaStream, onEnd: (spoke: boolean) => void): () => void {
  const context = new AudioContext();
  void context.resume();
  const analyser = context.createAnalyser();
  analyser.fftSize = 2048;
  context.createMediaStreamSource(stream).connect(analyser);
  const samples = new Float32Array(analyser.fftSize);
  let loud = 0;
  let spoke = false;
  let quietSince = performance.now();
  const timer = window.setInterval(() => {
    analyser.getFloatTimeDomainData(samples);
    const level = Math.sqrt(samples.reduce((sum, v) => sum + v * v, 0) / samples.length);
    const now = performance.now();
    loud = level > SPEECH_LEVEL ? loud + 1 : 0;
    // A single click or knock is not speech.
    if (loud >= 3) spoke = true;
    if (loud > 0 && spoke) quietSince = now;
    if (now - quietSince > (spoke ? SILENCE_MS : NOTHING_MS)) onEnd(spoke);
  }, 50);
  return () => {
    clearInterval(timer);
    void context.close();
  };
}

/** Records the microphone and has the server turn it into text. */
export function record(language: string, handsFree: boolean, onRecorded: () => void): Capture {
  let recorder: MediaRecorder | undefined;
  let stopped = false;
  let cancelled = false;
  /** Transcribers make up words for a recording without any. */
  let nothing = false;
  const stop = () => {
    stopped = true;
    if (recorder?.state === "recording") recorder.stop();
  };

  const run = async () => {
    if (!navigator.mediaDevices || typeof MediaRecorder === "undefined") throw new Error(NOT_ALLOWED);
    const { micDeviceId } = getPreferences();
    const media = navigator.mediaDevices;
    const stream = await media
      .getUserMedia({ audio: micConstraints(micDeviceId) })
      .catch((e: DOMException) => {
        if (e.name !== "OverconstrainedError") throw e;
        return media.getUserMedia({ audio: micDeviceId ? { deviceId: { ideal: micDeviceId } } : true });
      })
      .catch((e: DOMException) => {
        throw new Error(e.name === "NotFoundError" ? "연결된 마이크가 없습니다." : NOT_ALLOWED);
      });
    let unwatch: (() => void) | undefined;
    let audio: Blob;
    try {
      // Let go before the microphone was open.
      if (stopped) return "";
      const mimeType = ["audio/webm", "audio/mp4"].find((type) => MediaRecorder.isTypeSupported(type));
      const active = new MediaRecorder(stream, { mimeType });
      recorder = active;
      const chunks: Blob[] = [];
      const ended = new Promise<void>((resolve, reject) => {
        active.ondataavailable = (e) => chunks.push(e.data);
        active.onstop = () => resolve();
        active.onerror = () => reject(new Error("녹음하지 못했습니다."));
      });
      active.start();
      if (handsFree) {
        unwatch = watchSilence(stream, (spoke) => {
          nothing = !spoke;
          stop();
        });
      }
      await ended;
      audio = new Blob(chunks, { type: active.mimeType || mimeType });
    } finally {
      unwatch?.();
      stream.getTracks().forEach((track) => track.stop());
    }
    if (cancelled || nothing || audio.size === 0) return "";
    onRecorded();
    const { text } = await api.transcribeAudio(
      await readBase64(audio, "녹음"),
      audio.type.split(";")[0]!,
      language === "auto" ? undefined : language,
    );
    return text.trim();
  };

  return {
    text: run(),
    stop,
    cancel: () => {
      cancelled = true;
      stop();
    },
  };
}

/** Plays through the chosen speaker where the browser can choose one, otherwise the system's. */
export async function playThroughSpeaker(audio: HTMLAudioElement): Promise<void> {
  const { speakerDeviceId } = getPreferences();
  if (speakerDeviceId && typeof audio.setSinkId === "function") {
    await audio.setSinkId(speakerDeviceId).catch(() => {});
  }
  await audio.play();
}

/** Has the browser itself say a sentence. */
function sayInBrowser(text: string, { voice_id, language, speech_rate }: VoiceSettings): Utterance {
  const synthesis = window.speechSynthesis;
  if (!synthesis) throw new Error("이 창은 내장 음성 출력을 지원하지 않습니다.");
  return (signal) =>
    new Promise((resolve, reject) => {
      const voice = synthesis.getVoices().find((v) => v.voiceURI === voice_id || v.name === voice_id);
      const utterance = new SpeechSynthesisUtterance(text);
      utterance.rate = speechRate(speech_rate);
      utterance.lang = voice?.lang ?? localeOf(language);
      if (voice) utterance.voice = voice;
      const end = () => {
        clearInterval(watch);
        signal.removeEventListener("abort", interrupt);
        resolve();
      };
      const interrupt = () => {
        synthesis.cancel();
        end();
      };
      // Some engines lose `onend`, which would leave the next sentence waiting for it.
      let quiet = 0;
      const watch = window.setInterval(() => {
        quiet = synthesis.speaking || synthesis.pending ? 0 : quiet + 1;
        if (quiet >= 3) end();
      }, 250);
      signal.addEventListener("abort", interrupt);
      utterance.onend = end;
      utterance.onerror = (e) => {
        // No effect after an interruption, which has resolved it.
        reject(new Error(e.error));
        end();
      };
      synthesis.speak(utterance);
    });
}

/** Has the server turn a sentence into audio, which is then ready to be played. */
async function synthesize(text: string, voiceId: string | undefined, signal: AbortSignal): Promise<Utterance> {
  const reply = await api.speakText(text, voiceId, signal);
  const audio = new Audio(`data:${reply.mime_type};base64,${reply.audio_base64}`);
  return (signal) =>
    new Promise((resolve, reject) => {
      const interrupt = () => {
        audio.pause();
        resolve();
      };
      signal.addEventListener("abort", interrupt);
      audio.onended = () => {
        signal.removeEventListener("abort", interrupt);
        resolve();
      };
      audio.onerror = () => reject(new Error("오디오를 열 수 없습니다."));
      playThroughSpeaker(audio).then(() => {
        // Interrupted while the speaker was being chosen.
        if (signal.aborted) audio.pause();
      }, reject);
    });
}

/** Whether the user can see and use it: chats stay mounted behind whatever covers them. */
function isShowing({ element }: VoiceTarget): boolean {
  const el = element();
  return Boolean(
    el && el.getClientRects().length > 0 && !el.closest('[data-hidden="true"], [inert]'),
  );
}

/**
 * Talking to the AIs and hearing them. Once per window, as there is one
 * microphone and one speaker. `covered` says that the settings hide the chats.
 */
export function useVoice(online: boolean, settingsOpen: boolean, reserved = false) {
  const covered = settingsOpen || reserved;
  const [settings, setSettings] = useState(load);
  const [phase, setPhase] = useState<Phase>("idle");
  const [interim, setInterim] = useState("");
  const [speaking, setSpeaking] = useState(false);
  const [error, setError] = useState("");
  /** The settings for code that runs outside of rendering. */
  const latest = useRef(settings);
  const lastMode = useRef<VoiceMode>("push_to_talk");
  const targets = useRef(new Set<VoiceTarget>());
  const capture = useRef<{ target: VoiceTarget; capture: Capture } | null>(null);
  /** What is being said; replaced by every new speech. */
  const current = useRef<SpeechQueue | null>(null);
  const loop = useRef<Loop | null>(null);
  const [handsFreeLoop, setHandsFreeLoop] = useState(false);
  /** Takes the loop to its next step; replaced below, once listening is defined. */
  const proceed = useRef(() => {});
  /** The replies that were read out, which can arrive as deltas, as an event and as an answer. */
  const readOut = useRef(new Set<string>());
  /** Those being written, by the ID of the message. */
  const replies = useRef(new Map<string, Reply>());
  const hidden = useRef(covered);
  useEffect(() => {
    hidden.current = covered;
  }, [covered]);

  const apply = useCallback((next: VoiceSettings) => {
    latest.current = next;
    if (next.voice_mode !== "off") lastMode.current = next.voice_mode;
    setSettings(next);
    try {
      localStorage.setItem(KEY, JSON.stringify(next));
    } catch {
      // Without storage they last until the window closes.
    }
  }, []);

  // Also after the settings close, where they may have been changed.
  useEffect(() => {
    if (!online || settingsOpen) return;
    let stale = false;
    api.voiceSettings().then(
      (found) => {
        if (!stale) apply({ ...DEFAULTS, ...found });
      },
      () => {}, // an older server: the local ones stay
    );
    return () => {
      stale = true;
    };
  }, [online, settingsOpen, apply]);

  const hush = useCallback(() => {
    const interrupted = current.current;
    current.current = null;
    // Also drops the sentences to come and the requests for their audio.
    interrupted?.cancel();
    setSpeaking(false);
  }, []);

  /** In a loop, the user has the word next. */
  const stopSpeaking = useCallback(() => {
    hush();
    proceed.current();
  }, [hush]);

  /** Starts a speech that takes sentences until it is closed. */
  const openSpeech = useCallback(() => {
    hush();
    const voice = latest.current;
    const speech = new SpeechQueue(
      async (text, signal) =>
        voice.tts_backend === "browser"
          ? sayInBrowser(text, voice)
          : synthesize(text, voice.voice_id ?? undefined, signal),
      (problem) => {
        if (current.current !== speech) return;
        current.current = null;
        setSpeaking(false);
        if (problem) setError(`음성을 재생하지 못했습니다: ${problem.message}`);
        proceed.current();
      },
    );
    current.current = speech;
    setSpeaking(true);
    setError("");
    return speech;
  }, [hush]);

  const speak = useCallback(
    (markdown: string) => {
      const speech = openSpeech();
      const buffer = new SentenceBuffer();
      for (const sentence of [...buffer.push(markdown), ...buffer.flush()]) speech.add(sentence);
      speech.close();
    },
    [openSpeech],
  );

  /** Says the sentences of a reply that are ready, if it is to be read out at all. */
  const sayReply = useCallback(
    (id: string, reply: Reply) => {
      if (reply.held.length === 0) return;
      if (!reply.speech) {
        const { auto_speak_reply, voice_mode } = latest.current;
        // Never over the user, who may be talking already.
        // A spoken conversation is answered aloud, whatever the setting for other replies.
        if (!(auto_speak_reply || loop.current) || voice_mode === "off" || hidden.current || capture.current) return;
        if (readOut.current.size >= 200) {
          const oldest = readOut.current.values().next().value;
          if (oldest !== undefined) readOut.current.delete(oldest);
        }
        readOut.current.add(id);
        reply.speech = openSpeech();
      }
      // An interrupted speech takes no more of them.
      for (const sentence of reply.held.splice(0)) reply.speech.add(sentence);
    },
    [openSpeech],
  );

  /** Says what is left of a reply that is complete. It may come here twice. */
  const finishReply = useCallback(
    ({ id, session_id, content }: Message) => {
      let reply = replies.current.get(id);
      replies.current.delete(id);
      if (!reply && readOut.current.has(id)) return;
      // Deltas can get lost, but nothing is said twice.
      if (!reply || (!reply.speech && !content.startsWith(reply.raw))) reply = newReply(session_id);
      if (content.startsWith(reply.raw)) reply.held.push(...reply.buffer.push(content.slice(reply.raw.length)));
      reply.held.push(...reply.buffer.flush());
      sayReply(id, reply);
      reply.speech?.close();
    },
    [sayReply],
  );

  const cancelListening = useCallback(() => {
    const running = capture.current;
    if (!running) return;
    capture.current = null;
    running.capture.cancel();
    setPhase("idle");
  }, []);

  const stopListening = useCallback(() => capture.current?.capture.stop(), []);

  /** Ends the conversation, whoever has the word. A reply on its way still arrives. */
  const endLoop = useCallback(() => {
    const ending = loop.current;
    if (!ending) return;
    loop.current = null;
    clearTimeout(ending.timer);
    setHandsFreeLoop(false);
    cancelListening();
    hush();
  }, [cancelListening, hush]);

  const listen = useCallback(
    (target: VoiceTarget) => {
      if (capture.current || covered) return;
      // Barge-in: the user has the word.
      hush();
      setInterim("");
      const startedAt = performance.now();
      const { stt_backend, voice_mode, language } = latest.current;
      const handsFree = voice_mode === "hands_free_vad";
      let started: Capture;
      try {
        started =
          stt_backend === "browser"
            ? recognize(language, handsFree, setInterim)
            : record(language, handsFree, () => {
                if (capture.current?.capture === started) setPhase("transcribing");
              });
      } catch (e) {
        endLoop();
        setError((e as Error).message);
        return;
      }
      capture.current = { target, capture: started };
      setPhase("listening");
      const settle = (act: () => void) => {
        if (capture.current?.capture !== started) return; // cancelled
        capture.current = null;
        setPhase("idle");
        act();
      };
      started.text.then(
        (text) =>
          settle(() => {
            const talk = loop.current;
            if (!text) {
              if (!talk) return setError("말소리를 알아듣지 못했습니다. 다시 말씀해 주세요.");
              // Nobody said anything yet, unless the engine gives up right away every time.
              talk.duds = performance.now() - startedAt < DUD_MS ? talk.duds + 1 : 0;
              if (talk.duds < MAX_DUDS) return proceed.current();
              endLoop();
              return setError("음성 인식이 계속 바로 끝나 연속 대화를 마쳤습니다. 음성 설정을 확인하세요.");
            }
            // With voice off this is dictation, and nothing is sent from a chat out of sight.
            const turn = target.hear(text, latest.current.voice_mode !== "off" && isShowing(target));
            if (!talk) return;
            talk.duds = 0;
            talk.turn = turn;
            // Left in the input, it goes out together with what is said next.
            if (!turn) return proceed.current();
            void turn.then((reply) => {
              if (loop.current !== talk || talk.turn !== turn) return;
              talk.turn = null;
              if (reply) finishReply(reply);
              // Waits for the end of what is being said.
              proceed.current();
            });
          }),
        (e: Error) =>
          settle(() => {
            endLoop();
            setError(e.message);
          }),
      );
    },
    [covered, hush, endLoop, finishReply],
  );

  useEffect(() => {
    proceed.current = () => {
      const talk = loop.current;
      if (!talk) return;
      clearTimeout(talk.timer);
      talk.timer = window.setTimeout(() => {
        // Each of them calls again when it is over.
        if (loop.current !== talk || talk.turn || capture.current || current.current) return;
        if (latest.current.voice_mode !== "hands_free_vad" || !isShowing(talk.target)) endLoop();
        else listen(talk.target);
      }, ECHO_GAP_MS);
    };
  }, [listen, endLoop]);

  /** Started by the user. In the hands-free mode it begins a conversation that goes on until `endLoop`. */
  const startListening = useCallback(
    (target: VoiceTarget) => {
      if (capture.current || covered) return;
      setError("");
      if (latest.current.voice_mode === "hands_free_vad" && loop.current?.target !== target) {
        endLoop();
        loop.current = { target, turn: null, duds: 0 };
        setHandsFreeLoop(true);
      }
      listen(target);
    },
    [covered, listen, endLoop],
  );

  const register = useCallback(
    (target: VoiceTarget) => {
      targets.current.add(target);
      return () => {
        targets.current.delete(target);
        if (loop.current?.target === target) endLoop();
        if (capture.current?.target === target) cancelListening();
      };
    },
    [cancelListening, endLoop],
  );

  // Escape ends the conversation before it would leave the workspace.
  useEffect(() => {
    if (!handsFreeLoop) return;
    const onKey = (e: KeyboardEvent) => {
      // keyCode 229: it only cancels the composition of Korean text.
      if (e.key !== "Escape" || e.isComposing || e.keyCode === 229) return;
      if (document.querySelector("dialog[open]")) return;
      e.preventDefault();
      e.stopPropagation();
      endLoop();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [handsFreeLoop, endLoop]);

  const toggleMode = useCallback(async () => {
    const voice_mode = latest.current.voice_mode === "off" ? lastMode.current : "off";
    if (voice_mode === "off") {
      endLoop();
      cancelListening();
      hush();
    }
    setError("");
    apply({ ...latest.current, voice_mode });
    try {
      await api.saveVoiceSettings({ voice_mode });
    } catch {
      setError("음성 모드를 서버에 저장하지 못해 이 창에만 적용했습니다.");
    }
  }, [apply, cancelListening, endLoop, hush]);

  // The buttons that would stop them are out of reach.
  useEffect(() => {
    if (!covered) return;
    endLoop();
    cancelListening();
    hush();
  }, [covered, cancelListening, endLoop, hush]);

  useEffect(
    () => () => {
      endLoop();
      cancelListening();
      hush();
    },
    [cancelListening, endLoop, hush],
  );

  // Hold Option/Alt + Space to talk.
  const pushToTalk = settings.voice_mode === "push_to_talk";
  useEffect(() => {
    if (!pushToTalk) return;
    let held = false;
    const release = () => {
      if (held) stopListening();
      held = false;
    };
    const onDown = (e: KeyboardEvent) => {
      if (e.code !== "Space" || !e.altKey || e.ctrlKey || e.metaKey) return;
      if (document.querySelector("dialog[open]")) return;
      const target = [...targets.current].find(isShowing);
      if (!target) return;
      e.preventDefault(); // it types a space
      if (e.repeat || held || capture.current) return;
      held = true;
      startListening(target);
    };
    const onUp = (e: KeyboardEvent) => {
      if (e.code !== "Space" && e.key !== "Alt") return;
      // Letting go of the space would press a focused button.
      if (held && e.code === "Space") e.preventDefault();
      release();
    };
    window.addEventListener("keydown", onDown, true);
    window.addEventListener("keyup", onUp, true);
    // The release goes to another window.
    window.addEventListener("blur", release);
    return () => {
      release();
      window.removeEventListener("keydown", onDown, true);
      window.removeEventListener("keyup", onUp, true);
      window.removeEventListener("blur", release);
    };
  }, [pushToTalk, startListening, stopListening]);

  // Reads out replies to what this window asked, not those to Discord or automations,
  // sentence by sentence while they are being written.
  useEffect(() => {
    const asked = new Set<string>();
    return onEvent((event) => {
      if (event.type === "local.turn") {
        const { session_id, active } = event.data;
        if (active) return void asked.add(session_id);
        // The end of the reply may have been lost with the connection.
        const open = [...replies.current].filter(([, reply]) => reply.sessionId === session_id);
        window.setTimeout(() => {
          for (const [id, reply] of open) {
            if (replies.current.get(id) !== reply) continue;
            replies.current.delete(id);
            reply.speech?.close();
          }
        }, LATE_MS);
      } else if (event.type === "message.delta") {
        const { session_id, message_id, text } = event.data;
        if (!asked.has(session_id)) return;
        let reply = replies.current.get(message_id);
        if (!reply) {
          if (readOut.current.has(message_id)) return; // the answer was faster
          reply = newReply(session_id);
          replies.current.set(message_id, reply);
        }
        reply.raw += text;
        reply.held.push(...reply.buffer.push(text));
        sayReply(message_id, reply);
      } else if (event.type === "message.failed") {
        const { session_id, message_id } = event.data;
        asked.delete(session_id);
        const speech = replies.current.get(message_id)?.speech;
        replies.current.delete(message_id);
        // Also when the user has stopped the AI.
        if (speech && speech === current.current) stopSpeaking();
      } else if (event.type === "message.done" && event.data.role === "assistant") {
        if (asked.delete(event.data.session_id)) finishReply(event.data);
      }
    });
  }, [sayReply, finishReply, stopSpeaking]);

  return useMemo(
    () => ({
      settings,
      phase,
      /** What was understood so far, while listening. */
      interim,
      speaking,
      error,
      /** Listening starts again by itself after each reply. */
      handsFreeLoop,
      endLoop,
      register,
      startListening,
      stopListening,
      cancelListening,
      speak,
      stopSpeaking,
      toggleMode,
    }),
    [settings, phase, interim, speaking, error, handsFreeLoop, endLoop, register, startListening, stopListening, cancelListening, speak, stopSpeaking, toggleMode],
  );
}

export type Voice = ReturnType<typeof useVoice>;

export const VoiceContext = createContext<Voice | null>(null);

export function useVoiceContext(): Voice {
  const voice = useContext(VoiceContext);
  if (!voice) throw new Error("VoiceContext is missing");
  return voice;
}
