import { isTauri } from "@tauri-apps/api/core";
import { type ReactNode, useCallback, useEffect, useMemo, useState } from "react";
import { api } from "../api";
import type { LiveCallServer } from "../connection";
import { isLiveBackend } from "../liveAudio";
import { DEFAULT_LIVE_CALL_SHORTCUT } from "../overlayProtocol";
import { setPreferences, usePreferences } from "../preferences";
import { ShortcutRow } from "./ShortcutRow";
import type {
  LiveSyncStatus,
  LiveVoice,
  Node,
  VoiceSettings as VoiceConfig,
  VoiceSettingsChange,
} from "../types";
import { useLiveVoiceContext } from "../useLiveVoice";
import { groupLiveVoices, hasVoiceLibrary, isLiveVoiceUnder40, liveVoiceLabel } from "../voices";
import { PhoneIcon } from "./Icons";
import {
  Block,
  BUTTON,
  Card,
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

interface TextRowProps {
  title: string;
  hint: string;
  placeholder: string;
  value: string;
  disabled: boolean;
  onSave: (value: string) => void;
}

/** Saved with Enter or when it is left. */
export function TextRow({ title, hint, placeholder, value, disabled, onSave }: TextRowProps) {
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

const LIVE = [
  ["off", "끄기"],
  ["gemini_live", "Gemini Live"],
  ["openai_realtime", "OpenAI Realtime"],
] as const;

const LIVE_MODELS = {
  gemini_live: "models/gemini-2.5-flash-native-audio-preview-12-2025",
  openai_realtime: "gpt-realtime-2.1",
};

const LIVE_FALLBACK_MODELS = {
  gemini_live: "gemini-4-live",
  openai_realtime: "gpt-realtime-mini",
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

const LIVE_FALLBACK_KEYS = {
  gemini_live: {
    title: "Gemini Live 예비 API 키 (선택)",
    field: "live_google_fallback_api_key",
    saved: "live_google_fallback_key_set",
  },
  openai_realtime: {
    title: "OpenAI Realtime 예비 API 키 (선택)",
    field: "live_openai_fallback_api_key",
    saved: "live_openai_fallback_key_set",
  },
} as const;

const FALLBACK_HINT = "통화마다 기본 설정을 먼저 시도하고, 문제가 생기면 자동으로 예비로 전환합니다.";

interface LiveKeyRowProps {
  backend: keyof typeof LIVE_KEYS;
  /** The key used once the primary one fails. */
  fallback?: boolean;
  config: VoiceConfig;
  disabled: boolean;
  onChange: (update: VoiceSettingsChange) => void;
}

/** A key only for live calls; the server never sends it back. */
function LiveKeyRow({ backend, fallback = false, config, disabled, onChange }: LiveKeyRowProps) {
  const { title, field, saved } = (fallback ? LIVE_FALLBACK_KEYS : LIVE_KEYS)[backend];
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
        fallback
          ? `${FALLBACK_HINT} ${isSet ? "저장됨 · 바꿀 때만 입력하고" : "비워 두면 기본 API 키를 사용합니다."} Enter로 저장합니다.`
          : isSet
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
          onChange={(live_backend) => onChange({ live_backend, live_model: "", live_fallback_model: "", live_voice: "" })}
        />
      </Row>
      {backend !== "off" && (
        <>
          <LiveKeyRow backend={backend} config={config} disabled={disabled} onChange={onChange} />
          <LiveKeyRow fallback backend={backend} config={config} disabled={disabled} onChange={onChange} />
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
          <TextRow
            title="예비 모델 (선택)"
            hint={`${FALLBACK_HINT} 비워 두면 기본 모델을 사용합니다. Enter로 저장합니다.`}
            placeholder={`예: ${LIVE_FALLBACK_MODELS[backend]}`}
            value={config.live_fallback_model ?? ""}
            disabled={disabled}
            onSave={(live_fallback_model) => onChange({ live_fallback_model })}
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
  const model = hub.live_model || "기본 모델";
  const modelSummary = hub.live_fallback_model ? `${model} → ${hub.live_fallback_model}` : model;
  return [
    `허브: ${LIVE.find(([id]) => id === backend)?.[1]}`,
    modelSummary,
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

const setLiveCallShortcut = (liveCallShortcut: string) => setPreferences({ liveCallShortcut });

/**
 * Speech-to-speech calls, which do not use the STT backend below. Gemini Live
 * ones can be said by the TTS one, as set with the character (`live_output`).
 */
export function LiveCard({ config, nodes, online, busy, onChange }: LiveCardProps) {
  const live = useLiveVoiceContext();
  const { liveCallShortcutEnabled, liveCallShortcut, overlayShortcut, micShortcut } = usePreferences();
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
    const {
      live_google_api_key: _google,
      live_openai_api_key: _openai,
      live_google_fallback_api_key: _googleFallback,
      live_openai_fallback_api_key: _openaiFallback,
      ...shown
    } = update;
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
      keywords="라이브 통화 실시간 live call gemini openai realtime 전화 서버 노드 허브 기본값 단축키"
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
              <>
                <LiveKeyRow backend={backend} config={nodeConfig} disabled={nodeBusy} onChange={changeNode} />
                <LiveKeyRow fallback backend={backend} config={nodeConfig} disabled={nodeBusy} onChange={changeNode} />
              </>
            )
          )}
        </>
      )}
      <Row
        title="단축키로 라이브 통화 켜기 / 끄기"
        hint="끄면 다른 앱에서 이 키 조합을 그대로 쓸 수 있습니다."
      >
        <Switch
          label="단축키로 라이브 통화 켜기 / 끄기"
          checked={liveCallShortcutEnabled}
          onChange={(liveCallShortcutEnabled) => setPreferences({ liveCallShortcutEnabled })}
        />
      </Row>
      <ShortcutRow
        title="라이브 통화 단축키"
        hint="다른 앱을 쓰고 있어도 라이브 통화를 시작하거나 종료합니다. 누른 뒤 원하는 키 조합을 입력하세요. Esc로 취소합니다."
        value={liveCallShortcut}
        fallback={DEFAULT_LIVE_CALL_SHORTCUT}
        taken={[overlayShortcut, micShortcut]}
        command="live_call_set_shortcut"
        enabled={liveCallShortcutEnabled}
        onChange={setLiveCallShortcut}
      />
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
export function CallServerCard({ active }: { active: boolean }) {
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
