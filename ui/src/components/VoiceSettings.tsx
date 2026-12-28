import { isTauri } from "@tauri-apps/api/core";
import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, call } from "../api";
import type { LiveCallServer } from "../connection";
import { setPreferences, usePreferences } from "../preferences";
import type {
  LiveSyncStatus,
  LiveVoice,
  Node,
  VoiceInfo,
  VoiceList,
  VoiceMode,
  VoiceSettings as VoiceConfig,
  VoiceSettingsChange,
  VoiceTestResult,
} from "../types";
import { isLiveBackend } from "../liveAudio";
import { useLiveVoiceContext } from "../useLiveVoice";
import { playThroughSpeaker } from "../useVoice";
import { groupLiveVoices, hasVoiceLibrary, isKorean, isLiveVoiceUnder40, liveVoiceLabel, MAX_RATE, MIN_RATE, sortVoices, speechRate } from "../voices";
import { AudioDevices } from "./AudioDevices";
import { LiveCallHistory } from "./LiveCallHistory";
import { VoiceManager } from "./VoiceManager";
import { FolderIcon, MicIcon, PhoneIcon, SparklesIcon, VolumeIcon } from "./Icons";
import {
  Block,
  BUTTON,
  Card,
  CopyButton,
  Empty,
  FIELD,
  LoadError,
  MONO_FIELD,
  OutcomeText,
  PRIMARY,
  Row,
  Segmented,
  Switch,
  useJob,
} from "./SettingsParts";

type Choices = readonly (readonly [value: string, label: string, hint: string])[];

const MODES = [
  ["off", "끄기"],
  ["push_to_talk", "눌러서 말하기 (Option+Space)"],
  ["hands_free_vad", "핸즈프리 (VAD)"],
] as const satisfies readonly (readonly [VoiceMode, string])[];

const MODE_HINTS: Record<string, string> = {
  off: "마이크를 사용하지 않습니다.",
  push_to_talk: "누르고 있는 동안 말하고, 떼면 전송합니다.",
  hands_free_vad: "마이크 버튼을 한 번 누르면 답변 후 자동으로 다시 듣는 연속 대화가 이어집니다. Esc로 종료합니다.",
};

const STT: Choices = [
  ["browser", "브라우저 내장 (0원)", "설치 없이 바로 사용합니다."],
  ["local_whisper", "로컬 Whisper CLI (0원)", "서버에 설치된 Whisper로 변환합니다."],
  ["openai_api", "OpenAI Whisper API", "OpenAI API 키가 필요하며 요금이 발생합니다."],
  ["google_api", "Google Gemini Audio", "Google API 키가 필요하며 요금이 발생할 수 있습니다."],
];

const TTS: Choices = [
  ["macos_say", "macOS 기본 음성 (0원)", "서버가 macOS일 때 사용할 수 있습니다."],
  ["browser", "브라우저 내장 (0원)", "이 컴퓨터에 설치된 음성으로 읽습니다."],
  ["openai_api", "OpenAI TTS API", "OpenAI API 키가 필요하며 요금이 발생합니다."],
  ["edge_tts", "Edge TTS (무료 신경망)", "서버에 edge-tts가 필요합니다. 읽을 내용이 Microsoft로 전송됩니다."],
  ["local_piper", "로컬 Piper (0원)", "서버에 설치된 Piper로 읽습니다."],
  ["custom_http", "커스텀 HTTP TTS (Kokoro/Fish/ElevenLabs 등)", "직접 운영하거나 구독하는 TTS 서버로 읽습니다."],
  ["custom_cmd", "커스텀 CLI 명령", "서버에서 실행한 명령이 만든 음성을 재생합니다."],
];

const RATES = [1, 1.25, 1.5, 1.75] as const;
const RATE_STEP = 0.05;
const formatRate = (rate: number) => `${rate.toFixed(2).replace(/0$/, "")}x`;
const VOICES_DIR = "~/.local/share/kame-shell/voices/";

const LANGUAGES = [
  ["ko", "한국어 (ko)"],
  ["en", "영어 (en)"],
  ["auto", "자동 (auto)"],
] as const;

const SAMPLE = "안녕하세요, 카메 셸 음성 시스템이 정상 작동 중입니다.";

/**
 * For the voice endpoints, which `api` does not cover. Undefined when the answer has no body.
 */
export const voiceCall = <T,>(method: string, path: string, body?: unknown, signal?: AbortSignal) =>
  call<T | undefined>(method, path, body, signal);

function speakInBrowser(config: VoiceConfig, signal: AbortSignal): Promise<void> {
  if (!("speechSynthesis" in window)) {
    return Promise.reject(new Error("이 환경은 브라우저 내장 음성을 지원하지 않습니다."));
  }
  const speech = new SpeechSynthesisUtterance(SAMPLE);
  const voice = speechSynthesis.getVoices().find((v) => v.voiceURI === config.voice_id);
  if (voice) speech.voice = voice;
  speech.rate = speechRate(config.speech_rate);
  // The sample is Korean, so "auto" is too.
  speech.lang = voice?.lang ?? (config.language === "en" ? "en-US" : "ko-KR");
  return new Promise((resolve, reject) => {
    speech.onend = () => resolve();
    speech.onerror = (e) =>
      e.error === "canceled" || e.error === "interrupted"
        ? resolve()
        : reject(new Error(`음성을 재생하지 못했습니다: ${e.error}`));
    signal.addEventListener("abort", () => speechSynthesis.cancel(), { once: true });
    speechSynthesis.cancel();
    speechSynthesis.speak(speech);
  });
}

async function speakSample(config: VoiceConfig, signal: AbortSignal): Promise<void> {
  if (config.tts_backend === "browser") return speakInBrowser(config, signal);
  try {
    const speech = await voiceCall<{ audio_base64: string; mime_type: string }>(
      "POST",
      "/voice/speak",
      { text: SAMPLE },
      signal,
    );
    if (!speech?.audio_base64) throw new Error("서버가 음성을 보내지 않았습니다.");
    const audio = new Audio(`data:${speech.mime_type};base64,${speech.audio_base64}`);
    await new Promise<void>((resolve, reject) => {
      audio.onended = () => resolve();
      audio.onerror = () => reject(new Error("받은 음성을 재생할 수 없는 형식입니다."));
      signal.addEventListener("abort", () => (audio.pause(), resolve()), { once: true });
      playThroughSpeaker(audio).then(() => signal.aborted && audio.pause(), reject);
    });
  } catch (e) {
    if (!signal.aborted) throw e;
  }
}

/** The voices of this browser. Some load them only after the first look. */
function useBrowserVoices(): VoiceInfo[] {
  const [voices, setVoices] = useState<VoiceInfo[]>([]);
  useEffect(() => {
    const synthesis = window.speechSynthesis as SpeechSynthesis | undefined;
    if (!synthesis) return;
    const read = () =>
      setVoices(
        synthesis
          .getVoices()
          .map((v) => ({ id: v.voiceURI, name: v.name, language: v.lang, backend: "browser" })),
      );
    read();
    // Not an EventTarget in older WebKits.
    synthesis.addEventListener?.("voiceschanged", read);
    return () => synthesis.removeEventListener?.("voiceschanged", read);
  }, []);
  return voices;
}

interface BackendRowProps {
  title: string;
  choices: Choices;
  value: string;
  disabled: boolean;
  onChange: (value: string) => void;
}

function BackendRow({ title, choices, value, disabled, onChange }: BackendRowProps) {
  const current = choices.find(([id]) => id === value);
  return (
    <Row title={title} hint={current?.[2]}>
      <select
        aria-label={title}
        value={value}
        disabled={disabled}
        onChange={(e) => onChange(e.target.value)}
        className={`${FIELD} max-w-60`}
      >
        {/* Set by other means, e.g. the CLI. */}
        {!current && <option value={value}>{value || "지정 안 됨"}</option>}
        {choices.map(([id, label]) => (
          <option key={id} value={id}>
            {label}
          </option>
        ))}
      </select>
    </Row>
  );
}

const voiceLabel = ({ name, language, installed }: VoiceInfo) =>
  [name, language === "multi" ? "다국어" : language, installed === false && "준비 필요"].filter(Boolean).join(" · ");

interface VoiceRowProps {
  voices: VoiceInfo[];
  value: string;
  hint: string;
  disabled: boolean;
  onChange: (id: string) => void;
}

function VoiceRow({ voices, value, hint, disabled, onChange }: VoiceRowProps) {
  const korean = voices.filter(isKorean);
  const others = voices.filter((v) => !isKorean(v));
  const options = (some: VoiceInfo[]) =>
    some.map((v) => (
      <option key={v.id} value={v.id}>
        {voiceLabel(v)}
      </option>
    ));
  return (
    <Row title="보이스 선택" hint={hint}>
      <select
        aria-label="보이스 선택"
        value={value}
        disabled={disabled}
        onChange={(e) => onChange(e.target.value)}
        className={`${FIELD} max-w-60`}
      >
        <option value="">기본 음성</option>
        {value && !voices.some((v) => v.id === value) && <option value={value}>{value}</option>}
        {korean.length > 0 && <optgroup label="한국어">{options(korean)}</optgroup>}
        {others.length > 0 && <optgroup label="그 외">{options(others)}</optgroup>}
      </select>
    </Row>
  );
}

interface TextRowProps {
  title: string;
  hint: string;
  placeholder: string;
  value: string;
  disabled: boolean;
  onSave: (value: string) => void;
}

/** Saved with Enter or when it is left. */
function TextRow({ title, hint, placeholder, value, disabled, onSave }: TextRowProps) {
  const [draft, setDraft] = useState(value);
  useEffect(() => setDraft(value), [value]);
  const save = () => {
    if (draft.trim() !== value) onSave(draft.trim());
  };
  return (
    <Row title={title} hint={hint}>
      <input
        type="text"
        aria-label={title}
        value={draft}
        placeholder={placeholder}
        disabled={disabled}
        spellCheck={false}
        autoCapitalize="off"
        onChange={(e) => setDraft(e.target.value)}
        onBlur={save}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.nativeEvent.isComposing) save();
        }}
        className={`${MONO_FIELD} max-w-80`}
      />
    </Row>
  );
}

interface RateRowProps {
  value: number;
  disabled: boolean;
  onSave: (rate: number) => void;
}

/** Moves freely and saves once it is let go. */
function RateRow({ value, disabled, onSave }: RateRowProps) {
  const [rate, setRate] = useState(value);
  useEffect(() => setRate(value), [value]);
  const save = () => {
    if (rate !== value) onSave(rate);
  };
  return (
    <Row title="말하기 속도" hint="AI가 답변을 읽는 속도입니다.">
      <div className="flex w-80 shrink-0 flex-col gap-2">
        <div className="flex items-center gap-3">
          <input
            type="range"
            aria-label="말하기 속도"
            aria-valuetext={formatRate(rate)}
            min={MIN_RATE}
            max={MAX_RATE}
            step={RATE_STEP}
            value={rate}
            disabled={disabled}
            onChange={(e) => setRate(Number(e.target.value))}
            onPointerUp={save}
            onKeyUp={save}
            onBlur={save}
            className="min-w-0 flex-1 accent-shell"
          />
          <output className="w-11 text-right font-semibold tabular-nums">{formatRate(rate)}</output>
        </div>
        <div className="flex justify-end gap-1.5">
          {RATES.map((preset) => (
            <button
              key={preset}
              type="button"
              aria-pressed={rate === preset}
              disabled={disabled}
              onClick={() => {
                setRate(preset);
                if (preset !== value) onSave(preset);
              }}
              className="rounded-full border border-line px-2.5 text-xs leading-5.5 text-muted tabular-nums hover:bg-line hover:text-text aria-pressed:border-shell/60 aria-pressed:bg-shell/15 aria-pressed:text-shell disabled:opacity-40"
            >
              {preset === 1 ? "1.0x" : formatRate(preset)}
            </button>
          ))}
        </div>
      </div>
    </Row>
  );
}

/** How to get more voices than the ones that are there. */
function VoiceGuide({ directory }: { directory: string }) {
  return (
    <Card title="보이스 추가하기" keywords="voices onnx piper edge-tts 고품질 한국어 음성 폴더 설치">
      <Block>
        <div className="flex items-center gap-2">
          <FolderIcon className="text-muted" />
          <code className="selectable min-w-0 flex-1 font-mono text-xs break-all">{directory}</code>
          <CopyButton text={directory} />
        </div>
        <p className="mt-1.5 text-xs text-muted">
          <b className="font-medium text-text">Piper</b> · 서버의 이 폴더에 <code>.onnx</code> 파일과 같은 이름의{" "}
          <code>.onnx.json</code> 파일을 함께 넣으세요.
        </p>
      </Block>
      <Block>
        <div className="flex items-center gap-2">
          <SparklesIcon className="text-muted" />
          <code className="selectable min-w-0 flex-1 font-mono text-xs">pip install edge-tts</code>
          <CopyButton text="pip install edge-tts" />
        </div>
        <p className="mt-1.5 text-xs text-muted">
          <b className="font-medium text-text">Edge TTS</b> · 서버에 설치하면 무료 신경망 음성을 쓸 수 있습니다.
        </p>
      </Block>
      <Block>
        <div className="flex items-center gap-2">
          <VolumeIcon className="text-muted" />
          <span className="text-xs">시스템 설정 → 손쉬운 사용 → 음성 콘텐츠 → 시스템 음성 → 음성 관리</span>
        </div>
        <p className="mt-1.5 text-xs text-muted">
          <b className="font-medium text-text">macOS</b> · 고품질 한국어 음성을 내려받은 뒤 보이스 목록을 새로고침하세요.
        </p>
      </Block>
    </Card>
  );
}

const LIVE = [
  ["off", "끄기"],
  ["gemini_live", "Gemini Live"],
  ["openai_realtime", "OpenAI Realtime"],
] as const;

const LIVE_MODELS = {
  gemini_live: "models/gemini-2.5-flash-native-audio-preview-12-2025",
  openai_realtime: "gpt-realtime-2.1",
};

const LIVE_VOICES: Record<keyof typeof LIVE_MODELS, readonly string[]> = {
  gemini_live: ["Puck", "Charon", "Kore", "Fenrir", "Aoede", "Leda", "Orus", "Zephyr"],
  openai_realtime: ["marin", "cedar", "alloy", "ash", "ballad", "coral", "echo", "sage", "shimmer", "verse"],
};

const LIVE_IDLE = [
  ["5", "5분"],
  ["10", "10분"],
  ["30", "30분"],
  ["60", "60분"],
  ["0", "끄기"],
] as const;

const LIVE_KEYS = {
  gemini_live: { title: "Gemini Live API 키", field: "live_google_api_key", saved: "live_google_key_set" },
  openai_realtime: { title: "OpenAI Realtime API 키", field: "live_openai_api_key", saved: "live_openai_key_set" },
} as const;

interface LiveKeyRowProps {
  backend: keyof typeof LIVE_KEYS;
  config: VoiceConfig;
  disabled: boolean;
  onChange: (update: VoiceSettingsChange) => void;
}

/** A key only for live calls; the server never sends it back. */
function LiveKeyRow({ backend, config, disabled, onChange }: LiveKeyRowProps) {
  const { title, field, saved } = LIVE_KEYS[backend];
  const [draft, setDraft] = useState("");
  useEffect(() => setDraft(""), [backend]);
  const isSet = config[saved] === true;
  const save = () => {
    if (!draft.trim()) return;
    onChange({ [field]: draft.trim() });
    setDraft("");
  };
  return (
    <Row
      title={title}
      hint={
        isSet
          ? "저장됨 · 라이브 통화에만 사용합니다. 바꿀 때만 입력하고 Enter로 저장합니다."
          : "비워 두면 API 프로바이더 탭의 키나 환경 변수를 사용합니다. Enter로 저장합니다."
      }
    >
      <div className="flex items-center gap-2">
        <input
          type="password"
          aria-label={title}
          autoComplete="off"
          value={draft}
          placeholder={isSet ? "저장됨 · 바꿀 때만 입력" : "API 키 붙여넣기"}
          disabled={disabled}
          spellCheck={false}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={save}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.nativeEvent.isComposing) save();
          }}
          className={`${MONO_FIELD} max-w-80`}
        />
        {isSet && (
          <button type="button" disabled={disabled} onClick={() => onChange({ [field]: "" })} className={BUTTON}>
            지우기
          </button>
        )}
      </div>
    </Row>
  );
}

interface LiveFieldsProps {
  config: VoiceConfig;
  disabled: boolean;
  onChange: (update: VoiceSettingsChange) => void;
  children?: ReactNode;
}

/** The engine, its key, model and idle time; children show only while an engine is on. */
function LiveFields({ config, disabled, onChange, children }: LiveFieldsProps) {
  const backend = isLiveBackend(config.live_backend) ? config.live_backend : "off";
  const library = backend === "gemini_live" && hasVoiceLibrary(config.live_model);
  const [libraryVoices, setLibraryVoices] = useState<LiveVoice[]>([]);
  const [libraryError, setLibraryError] = useState("");
  useEffect(() => {
    setLibraryVoices([]);
    setLibraryError("");
    if (!library) return;
    let stale = false;
    api.liveVoices().then(
      (list) => {
        if (stale) return;
        const filtered = list.filter(isLiveVoiceUnder40);
        setLibraryVoices(filtered);
        if (filtered.length === 0) setLibraryError("Google이 제공하는 한국어·일본어 목소리가 없습니다.");
      },
      (e: Error) => !stale && setLibraryError(`목소리 목록을 불러오지 못했습니다: ${e.message}`),
    );
    return () => {
      stale = true;
    };
    // A new key may be able to list them.
  }, [library, config.live_google_key_set]);
  const known = (voice: string) =>
    backend !== "off" && (LIVE_VOICES[backend].includes(voice) || libraryVoices.some((v) => v.id === voice));
  return (
    <>
      <Row title="통화 엔진">
        <Segmented
          label="통화 엔진"
          value={backend}
          options={LIVE}
          disabled={disabled}
          // The model and voice belonged to the other backend; empty uses defaults.
          onChange={(live_backend) => onChange({ live_backend, live_model: "", live_voice: "" })}
        />
      </Row>
      {backend !== "off" && (
        <>
          <LiveKeyRow backend={backend} config={config} disabled={disabled} onChange={onChange} />
          <Row title="목소리 (선택)" hint={
              libraryError || "아래 모델에서 쓸 수 있는 목소리만 나옵니다. 다음 통화부터 적용됩니다."
            }
          >
            <select
              aria-label="목소리 (선택)"
              title={libraryVoices.find((v) => v.id === config.live_voice)?.description ?? undefined}
              value={config.live_voice ?? ""}
              disabled={disabled}
              onChange={(e) => onChange({ live_voice: e.target.value })}
              className={`${FIELD} max-w-60`}
            >
              <option value="">기본 목소리</option>
              {config.live_voice && !known(config.live_voice) && (
                <option value={config.live_voice}>
                  {config.live_voice}
                  {!library && " (이 모델에서 지원 안 될 수 있음)"}
                </option>
              )}
              {groupLiveVoices(libraryVoices).map(([label, voices]) => (
                <optgroup key={label} label={label}>
                  {voices.map((voice) => (
                    <option key={voice.id} value={voice.id}>
                      {liveVoiceLabel(voice)}
                    </option>
                  ))}
                </optgroup>
              ))}
              <optgroup label="다국어">
                {LIVE_VOICES[backend].map((voice) => (
                  <option key={voice} value={voice}>
                    {voice}
                  </option>
                ))}
              </optgroup>
            </select>
          </Row>
          <TextRow
            title="모델 (선택)"
            hint="비워 두면 기본 모델을 사용합니다. Enter로 저장합니다."
            placeholder={LIVE_MODELS[backend]}
            value={config.live_model ?? ""}
            disabled={disabled}
            onSave={(live_model) =>
              // A voice of the library is unknown to the other models.
              onChange(
                config.live_voice && !LIVE_VOICES[backend].includes(config.live_voice) && library && !hasVoiceLibrary(live_model)
                  ? { live_model, live_voice: "" }
                  : { live_model },
              )
            }
          />
          <Row title="자동 종료 대기 시간" hint="이 시간 동안 대화가 없으면 통화를 끊어 요금을 아낍니다.">
            <Segmented
              label="자동 종료 대기 시간"
              value={String(config.live_idle_minutes ?? 10)}
              options={LIVE_IDLE}
              disabled={disabled}
              onChange={(minutes) => onChange({ live_idle_minutes: Number(minutes) })}
            />
          </Row>
          {children}
        </>
      )}
    </>
  );
}

/** What a node inherits from the hub, in one line. */
function liveSummary(hub: VoiceConfig): string {
  const backend = isLiveBackend(hub.live_backend) ? hub.live_backend : "off";
  if (backend === "off") return "허브: 끄기";
  const idle = hub.live_idle_minutes ?? 10;
  return [
    `허브: ${LIVE.find(([id]) => id === backend)?.[1]}`,
    hub.live_model || "기본 모델",
    hub.live_voice || "기본 목소리",
    idle ? `${idle}분 후 종료` : "자동 종료 끄기",
  ].join(" · ");
}

interface LiveCardProps {
  config: VoiceConfig;
  nodes: Node[];
  online: boolean;
  busy: boolean;
  onChange: (update: VoiceSettingsChange) => void;
}

/**
 * Speech-to-speech calls, which do not use the STT backend below. Gemini Live
 * ones can be said by the TTS one, as set with the character (`live_output`).
 */
function LiveCard({ config, nodes, online, busy, onChange }: LiveCardProps) {
  const live = useLiveVoiceContext();
  const backend = isLiveBackend(config.live_backend) ? config.live_backend : "off";
  // The hub's own settings are the default of every other node.
  const others = useMemo(() => nodes.filter((n) => n.mode !== "hub" && n.mode !== "offline"), [nodes]);
  const [nodeId, setNodeId] = useState("");
  const [nodeConfigs, setNodeConfigs] = useState<Record<string, VoiceConfig>>({});
  const [nodeError, setNodeError] = useState("");
  const saving = useJob<"save">();
  const selected = others.find((n) => n.id === nodeId);
  const nodeConfig = selected && nodeConfigs[selected.id];

  const loadNode = useCallback(
    (id: string) =>
      api.nodeVoiceSettings(id).then(
        (found) => setNodeConfigs((now) => ({ ...now, [id]: found })),
        (e: Error) => setNodeError(e.message),
      ),
    [],
  );
  useEffect(() => {
    if (!online) return;
    for (const n of others) void loadNode(n.id).catch(() => undefined);
  }, [online, others, loadNode]);
  useEffect(() => setNodeError(""), [nodeId]);

  const changeNode = (update: VoiceSettingsChange) => {
    if (!selected || !nodeConfig) return;
    const id = selected.id;
    const before = nodeConfig;
    const { live_google_api_key: _google, live_openai_api_key: _openai, ...shown } = update;
    const merge = (part?: Partial<VoiceConfig>) =>
      setNodeConfigs((now) => ({ ...now, [id]: { ...(now[id] ?? before), ...part } }));
    merge(shown);
    void saving.run("save", async () => {
      try {
        const saved = await api.saveNodeVoiceSettings(id, update);
        merge(saved);
      } catch (e) {
        setNodeConfigs((now) => ({ ...now, [id]: before }));
        throw e;
      }
    });
  };
  const nodeBusy = busy || saving.working !== undefined;
  const inherits = nodeConfig?.live_override !== true;

  return (
    <Card
      title="실시간 네이티브 음성 통화 (초저지연)"
      hint="아래에 통화 엔진의 API 키를 저장하면 0.3초 지연으로 사람처럼 실시간 통화하며 kame-shell 서버 작업을 지시할 수 있습니다."
      keywords="라이브 통화 실시간 live call gemini openai realtime 전화 서버 노드 허브 기본값"
    >
      {others.length > 0 && (
        <Row title="서버" hint="허브 설정이 다른 서버의 기본값입니다.">
          <select
            aria-label="서버"
            value={selected?.id ?? ""}
            onChange={(e) => setNodeId(e.target.value)}
            className={`${FIELD} max-w-60`}
          >
            <option value="">허브 (기본값)</option>
            {others.map((n) => (
              <option key={n.id} value={n.id}>
                {n.name}
                {nodeConfigs[n.id]?.live_override && " (별도 설정)"}
              </option>
            ))}
          </select>
        </Row>
      )}
      {!selected ? (
        <LiveFields config={config} disabled={busy} onChange={onChange}>
          <Row title="라이브 통화" hint="말하는 도중에 끼어들 수 있습니다. 통화 요금은 API 키의 계정에 청구됩니다.">
            <button
              type="button"
              disabled={!online || busy || live.active}
              onClick={() => backend !== "off" && live.start(backend)}
              className={`${PRIMARY} flex items-center gap-1.5`}
            >
              <PhoneIcon size={14} />
              {live.active ? "통화 중" : "라이브 통화 시작"}
            </button>
          </Row>
        </LiveFields>
      ) : !nodeConfig ? (
        nodeError ? (
          <LoadError what="이 서버의 음성 설정을" error={nodeError} onRetry={() => void loadNode(selected.id)} />
        ) : (
          <Empty>불러오는 중…</Empty>
        )
      ) : (
        <>
          <Row title="허브 기본값 사용" hint={inherits ? liveSummary(config) : "이 서버만의 설정을 사용합니다."}>
            <Switch
              label="허브 기본값 사용"
              checked={inherits}
              disabled={nodeBusy}
              onChange={(use) => changeNode({ live_override: !use })}
            />
          </Row>
          {!inherits ? (
            <LiveFields config={nodeConfig} disabled={nodeBusy} onChange={changeNode} />
          ) : (
            // Keys are never taken from the hub.
            backend !== "off" && (
              <LiveKeyRow backend={backend} config={nodeConfig} disabled={nodeBusy} onChange={changeNode} />
            )
          )}
        </>
      )}
      {saving.outcome && (
        <Block>
          <OutcomeText outcome={saving.outcome} />
        </Block>
      )}
    </Card>
  );
}

const CALL_SERVERS = [
  ["auto", "자동"],
  ["hub", "허브"],
  ["local", "이 기기"],
] as const satisfies readonly (readonly [LiveCallServer, string])[];

const CALL_SERVER_HINTS: Record<LiveCallServer, string> = {
  auto: "허브에서 실행하고, 허브에 연결할 수 없으면 이 기기에서 실행합니다.",
  hub: "항상 허브에서 실행합니다.",
  local: "항상 이 기기에서 실행합니다. 이 기기에 저장된 API 키와 컴퓨터 유즈 설정을 사용합니다.",
};

function syncSummary(status: LiveSyncStatus): string {
  if (!status.follows_hub) return "이 서버는 따르는 허브가 없어 자체 설정을 사용합니다.";
  const { settings } = status;
  const backend = isLiveBackend(settings?.live_backend) ? settings.live_backend : "off";
  return [
    status.synced_at ? `마지막 동기화 ${new Date(status.synced_at).toLocaleString()}` : "아직 동기화하지 않음",
    status.hub_reachable === false && (status.cached ? "허브 연결 안 됨, 저장된 설정 사용 중" : "허브 연결 안 됨"),
    status.hub_reachable !== false && status.cached && "오프라인용 설정 저장됨",
    settings?.live_character_name,
    settings && LIVE.find(([id]) => id === backend)?.[1],
  ]
    .filter(Boolean)
    .join(" · ");
}

/** Which server runs live calls, and what this machine has for running them. */
function CallServerCard({ active }: { active: boolean }) {
  const { liveCallServer } = usePreferences();
  const [status, setStatus] = useState<LiveSyncStatus>();
  const [error, setError] = useState("");
  const syncing = useJob<"sync">();
  // A browser only knows the server it is connected to.
  const desktop = isTauri();

  useEffect(() => {
    if (!active) return;
    api.liveSyncStatus().then(
      (found) => {
        setStatus(found);
        setError("");
      },
      (e: Error) => setError(e.message),
    );
  }, [active]);

  const sync = () =>
    void syncing.run("sync", async () => {
      setStatus(await api.syncLive());
      setError("");
    });
  const problem = error || status?.error || status?.calls_error;

  return (
    <Card title="통화 실행 서버" keywords="라이브 통화 허브 로컬 이 기기 자동 동기화 오프라인 sync">
      <Row
        title="통화 실행 서버"
        hint={desktop ? CALL_SERVER_HINTS[liveCallServer] : "브라우저에서는 연결된 서버에서 실행합니다."}
      >
        <Segmented<LiveCallServer>
          label="통화 실행 서버"
          value={desktop ? liveCallServer : "auto"}
          options={CALL_SERVERS}
          disabled={!desktop}
          onChange={(liveCallServer) => setPreferences({ liveCallServer })}
        />
      </Row>
      <Row
        title="허브 설정 동기화"
        hint={
          <>
            {status ? syncSummary(status) : !error && "불러오는 중…"}
            {problem && (
              <span role="alert" className="selectable block text-danger">
                {problem}
              </span>
            )}
          </>
        }
      >
        <button
          type="button"
          disabled={syncing.working !== undefined || status?.follows_hub === false}
          onClick={sync}
          className={BUTTON}
        >
          {syncing.working ? "동기화 중…" : "지금 동기화"}
        </button>
      </Row>
      {syncing.outcome && (
        <Block>
          <OutcomeText outcome={syncing.outcome} />
        </Block>
      )}
    </Card>
  );
}

interface Props {
  nodes: Node[];
  online: boolean;
  active: boolean;
}

export function VoiceSettings({ nodes, online, active }: Props) {
  const [config, setConfig] = useState<VoiceConfig>();
  const [error, setError] = useState("");
  const saving = useJob<"save">();
  const testing = useJob<"test" | "speak">();
  const [test, setTest] = useState<VoiceTestResult>();
  const preview = useRef<AbortController>(undefined);
  const [list, setList] = useState<VoiceList>();
  const [listError, setListError] = useState("");
  const browserVoices = useBrowserVoices();
  const backend = config?.tts_backend;
  const voices = useMemo(
    () =>
      sortVoices(
        backend === "browser" ? browserVoices : (list?.voices ?? []).filter((v) => v.backend === backend),
      ),
    [backend, browserVoices, list],
  );

  const load = useCallback(
    () =>
      voiceCall<VoiceConfig>("GET", "/voice/settings").then(
        (found) => {
          setConfig(found);
          setError(found ? "" : "서버의 응답이 비어 있습니다.");
        },
        (e: Error) => setError(e.message),
      ),
    [],
  );
  const loadVoices = useCallback(
    () =>
      api.voiceList().then(
        (found) => {
          setList(found);
          setListError("");
        },
        (e: Error) => setListError(e.message),
      ),
    [],
  );
  useEffect(() => {
    if (!active || !online) return;
    void load();
    void loadVoices();
  }, [active, online, load, loadVoices]);

  // Leaving the section ends the preview, even one that has yet to arrive.
  useEffect(() => () => preview.current?.abort(), [active]);

  if (!config) {
    return (
      <Card title="음성 대화" keywords="음성 모드 stt tts 언어">
        {error ? (
          <LoadError what="음성 설정을" error={error} onRetry={() => void load()} />
        ) : (
          <Empty>{online ? "불러오는 중…" : "서버에 연결되면 표시됩니다."}</Empty>
        )}
      </Card>
    );
  }

  const busy = !online || saving.working !== undefined || testing.working !== undefined;
  const change = (update: VoiceSettingsChange) => {
    testing.clear();
    setTest(undefined);
    // Keys are not kept here; the reply says whether they are saved.
    const { live_google_api_key: _google, live_openai_api_key: _openai, ...shown } = update;
    setConfig((now) => now && { ...now, ...shown });
    void saving.run("save", async () => {
      try {
        const saved = await voiceCall<Partial<VoiceConfig>>("PUT", "/voice/settings", update);
        setConfig((now) => now && { ...now, ...saved });
      } catch (e) {
        setConfig(config);
        throw e;
      }
    });
  };
  const isCustom = config.tts_backend === "custom_http" || config.tts_backend === "custom_cmd";

  return (
    <>
      <LiveCard config={config} nodes={nodes} online={online} busy={busy} onChange={change} />
      <CallServerCard active={active} />
      <LiveCallHistory />
      <Card title="음성 대화" keywords="음성 모드 push to talk option space 핸즈프리 vad 언어 한국어 영어">
        <Row title="음성 모드" hint={MODE_HINTS[config.voice_mode]}>
          <Segmented<VoiceMode>
            label="음성 모드"
            value={config.voice_mode}
            options={MODES}
            disabled={busy}
            onChange={(voice_mode) => change({ voice_mode })}
          />
        </Row>
        <Row title="언어" hint="말하고 듣는 언어입니다.">
          <Segmented<string>
            label="언어"
            value={config.language}
            options={LANGUAGES}
            disabled={busy}
            onChange={(language) => change({ language })}
          />
        </Row>
      </Card>
      <Card
        title="음성 엔진"
        action={
          <button type="button" disabled={!online} onClick={() => void loadVoices()} className={BUTTON}>
            보이스 새로고침
          </button>
        }
        keywords={["stt tts 음성 인식 음성 출력 보이스 말하기 속도 speech rate", ...[...STT, ...TTS].map(([, label]) => label)].join(" ")}
      >
        <BackendRow
          title="음성 인식 (STT)"
          choices={STT}
          value={config.stt_backend}
          disabled={busy}
          onChange={(stt_backend) => change({ stt_backend })}
        />
        <BackendRow
          title="음성 출력 (TTS)"
          choices={TTS}
          value={config.tts_backend}
          disabled={busy}
          // The voice was one of the other backend; empty is the default one.
          onChange={(tts_backend) => change({ tts_backend, voice_id: "" })}
        />
        {config.tts_backend === "custom_http" && (
          <TextRow
            title="HTTP TTS 주소"
            hint="OpenAI /v1/audio/speech와 호환되는 주소입니다. Enter로 저장합니다."
            placeholder="http://127.0.0.1:8880/v1/audio/speech"
            value={config.custom_tts_url ?? ""}
            disabled={busy}
            onSave={(custom_tts_url) => change({ custom_tts_url })}
          />
        )}
        {config.tts_backend === "custom_cmd" && (
          <TextRow
            title="CLI 명령"
            hint="{out}에 음성 파일을 만드는 명령입니다. {text} {voice} {rate}도 쓸 수 있습니다. Enter로 저장합니다."
            placeholder="my-tts --speed {rate} --out {out} {text}"
            value={config.custom_tts_cmd ?? ""}
            disabled={busy}
            onSave={(custom_tts_cmd) => change({ custom_tts_cmd })}
          />
        )}
        {config.tts_backend === "custom_http" && config.custom_tts_url ? (
          <TextRow
            title="보이스 ID"
            hint="아래 '목소리 선택' 카드에서 클릭해 바꾸거나 직접 ID를 입력할 수 있습니다. Enter로 저장합니다."
            placeholder="기본 음성"
            value={config.voice_id ?? ""}
            disabled={busy}
            onSave={(voice_id) => change({ voice_id })}
          />
        ) : isCustom && voices.length === 0 ? (
          <TextRow
            title="보이스 ID"
            hint="엔진이 보이스를 구분한다면 그 이름을 입력하세요."
            placeholder="기본 음성"
            value={config.voice_id ?? ""}
            disabled={busy}
            onSave={(voice_id) => change({ voice_id })}
          />
        ) : (
          <VoiceRow
            voices={voices}
            value={config.voice_id ?? ""}
            disabled={busy}
            hint={
              config.tts_backend !== "browser" && listError
                ? `보이스 목록을 불러오지 못했습니다: ${listError}`
                : voices.length > 0
                  ? voices.every((v) => v.installed === false)
                    ? "이 엔진에 필요한 프로그램이나 API 키가 아직 서버에 없습니다."
                    : `${voices.length}개의 보이스를 사용할 수 있습니다.`
                  : "찾은 보이스가 없어 기본 음성으로 읽습니다."
            }
            onChange={(voice_id) => change({ voice_id })}
          />
        )}
        <RateRow
          value={speechRate(config.speech_rate)}
          // Stays enabled while saving, which would take the focus from it.
          disabled={!online}
          onSave={(speech_rate) => change({ speech_rate })}
        />
        <Row
          title="AI 답변 자동 음성 읽기"
          hint="코드 블록은 자동으로 건너뛰고 설명만 자연스럽게 읽어줍니다."
        >
          <Switch
            label="AI 답변 자동 음성 읽기"
            checked={Boolean(config.auto_speak_reply)}
            disabled={busy}
            onChange={(auto_speak_reply) => change({ auto_speak_reply })}
          />
        </Row>
      </Card>
      {saving.outcome && <OutcomeText outcome={saving.outcome} className="px-1" />}
      {config.tts_backend === "custom_http" && config.custom_tts_url && (
        <VoiceManager
          voices={voices}
          selectedId={config.voice_id ?? ""}
          disabled={busy}
          online={online}
          canClone={true}
          onSelect={(voice_id) => change({ voice_id })}
          onRefresh={loadVoices}
        />
      )}
      <AudioDevices
        active={active}
        browserStt={config.stt_backend === "browser"}
        browserTts={config.tts_backend === "browser"}
      />
      <VoiceGuide directory={list?.voices_dir ?? VOICES_DIR} />
      <Card title="음성 테스트" keywords="연결 상태 확인 tts 미리 듣기">
        <Row
          title="현재 설정 확인"
          hint={
            testing.outcome ? (
              <OutcomeText outcome={testing.outcome} />
            ) : test ? (
              <>
                <OutcomeText outcome={{ ok: test.stt_ok, message: `음성 인식: ${test.stt_message}` }} />
                <OutcomeText outcome={{ ok: test.tts_ok, message: `음성 출력: ${test.tts_message}` }} />
              </>
            ) : (
              "위에서 고른 음성 엔진을 확인합니다."
            )
          }
        >
          <button
            type="button"
            disabled={busy}
            onClick={() => {
              setTest(undefined);
              void testing.run("test", async () => setTest(await voiceCall<VoiceTestResult>("POST", "/voice/test", {})));
            }}
            className={BUTTON}
          >
            <span className="flex items-center gap-1.5">
              <MicIcon size={14} /> {testing.working === "test" ? "확인 중…" : "연결 상태 확인"}
            </span>
          </button>
          <button
            type="button"
            disabled={busy}
            onClick={() => {
              preview.current = new AbortController();
              void testing.run("speak", () => speakSample(config, preview.current!.signal));
            }}
            className={PRIMARY}
          >
            {testing.working === "speak" ? (
              "재생 중…"
            ) : (
              <span className="flex items-center gap-1.5">
                <VolumeIcon size={14} /> TTS 미리 듣기
              </span>
            )}
          </button>
        </Row>
      </Card>
    </>
  );
}
