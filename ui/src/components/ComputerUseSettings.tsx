import { isTauri } from "@tauri-apps/api/core";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api } from "../api";
import { baseModel, modelEntries } from "../modelList";
import { showPointer } from "../pointerBridge";
import { OS_NAMES, hasGui, type AiProfile, type Node, type VoiceSettings, type VoiceSettingsChange } from "../types";
import { POINTER_SHAPES, setPreferences, usePreferences, type PointerShape } from "../preferences";
import { Card, Empty, FIELD, Guide, Row, Segmented, Switch } from "./SettingsParts";

const SHAPE_LABELS: Record<PointerShape, string> = { arrow: "화살표", clover: "클로버", dot: "점" };

const DIRECT_AI = "gemini_flash_direct";
const DIRECT_LABEL = "Gemini Flash 직접 실행 (초고속 · API)";
const DIRECT_DEFAULT_MODEL = "gemini-3.5-flash-lite";
const DIRECT_MODELS = [DIRECT_DEFAULT_MODEL, "gemini-2.5-flash", "gemini-2.5-flash-lite"];
const EFFORT_OPTIONS: [string, string][] = [
  ["", "기본"],
  ["low", "낮음"],
  ["medium", "중간"],
  ["high", "높음"],
  ["max", "최대"],
];

interface Props {
  nodes: Node[];
  profiles: AiProfile[];
  online: boolean;
  active: boolean;
  onComputerUse: (nodeId: string, enabled: boolean) => Promise<void>;
}

export function ComputerUseSettings({ nodes, profiles, online, active, onComputerUse }: Props) {
  const { pointerEnabled, pointerShape } = usePreferences();
  const [pending, setPending] = useState<ReadonlySet<string>>(new Set());
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [config, setConfig] = useState<VoiceSettings | null>(null);
  const [cfgError, setCfgError] = useState("");
  const [saving, setSaving] = useState(false);
  const [testError, setTestError] = useState("");

  const [models, setModels] = useState<string[]>([]);
  const [loadingModels, setLoadingModels] = useState(false);
  const [modelsFailed, setModelsFailed] = useState(false);
  const modelReq = useRef(0);

  const machines = useMemo(() => nodes.filter(hasGui), [nodes]);
  const headless = nodes.filter((n) => !hasGui(n)).map((n) => n.name);
  const others = useMemo(() => nodes.filter((n) => n.mode !== "hub" && n.mode !== "offline"), [nodes]);
  const [nodeId, setNodeId] = useState("");
  const [nodeConfigs, setNodeConfigs] = useState<Record<string, VoiceSettings>>({});
  const [nodeError, setNodeError] = useState("");
  const selected = others.find((n) => n.id === nodeId);
  const nodeConfig = selected ? nodeConfigs[selected.id] : undefined;
  const activeConfig = selected ? nodeConfig : config;
  const inherits = Boolean(selected && nodeConfig && nodeConfig.live_override !== true);

  useEffect(() => {
    if (!active || !online) return;
    let cancelled = false;
    setCfgError("");
    api
      .voiceSettings()
      .then((next) => {
        if (!cancelled) setConfig(next);
      })
      .catch((e) => {
        if (!cancelled) setCfgError((e as Error).message);
      });
    for (const n of others) {
      api.nodeVoiceSettings(n.id).then(
        (found) => {
          if (!cancelled) setNodeConfigs((now) => ({ ...now, [n.id]: found }));
        },
        (e: Error) => {
          if (!cancelled) setNodeError((prev) => prev || e.message);
        },
      );
    }
    return () => {
      cancelled = true;
    };
  }, [active, online, others]);

  useEffect(() => setNodeError(""), [nodeId]);

  const update = async (change: VoiceSettingsChange) => {
    setSaving(true);
    setCfgError("");
    setNodeError("");
    try {
      if (selected && nodeConfig) {
        const saved = await api.saveNodeVoiceSettings(selected.id, change);
        setNodeConfigs((now) => ({
          ...now,
          [selected.id]: { ...(now[selected.id] ?? nodeConfig), ...saved },
        }));
      } else {
        const saved = await api.saveVoiceSettings(change);
        setConfig(saved);
      }
    } catch (e) {
      const message = (e as Error).message;
      if (selected) setNodeError(message);
      else setCfgError(message);
    } finally {
      setSaving(false);
    }
  };

  /** A click in the middle of the screen, then some keys, drawn without any real input. */
  const testPointer = async () => {
    setTestError("");
    const x = Math.round(window.screen.width / 2);
    const y = Math.round(window.screen.height / 2);
    try {
      await showPointer({ node_id: "", action: "click", x, y, text_preview: null });
      await new Promise((done) => setTimeout(done, 800));
      await showPointer({ node_id: "", action: "type", x: null, y: null, text_preview: "테스트 커서" });
    } catch (e) {
      setTestError(String(e));
    }
  };

  const toggle = async (id: string, enabled: boolean) => {
    setPending((all) => new Set(all).add(id));
    setErrors(({ [id]: _, ...others }) => others);
    try {
      await onComputerUse(id, enabled);
    } catch (e) {
      setErrors((all) => ({ ...all, [id]: (e as Error).message }));
    } finally {
      setPending((all) => new Set([...all].filter((other) => other !== id)));
    }
  };

  const mainNode = useMemo(
    () => nodes.find((n) => n.is_main_host) ?? machines.find((n) => n.mode !== "offline") ?? nodes[0],
    [nodes, machines],
  );
  const targetNode = selected ?? mainNode;

  const savedAi = activeConfig?.live_computer_use_ai ?? "";
  const selectedProfile = useMemo(() => {
    if (savedAi) {
      const lower = savedAi.toLowerCase();
      return (
        profiles.find((p) => p.id === savedAi || p.name.toLowerCase() === lower) ??
        profiles.find((p) => p.provider.toLowerCase().includes(lower)) ??
        null
      );
    }
    if (targetNode?.primary_ai_profile_id) {
      return profiles.find((p) => p.id === targetNode.primary_ai_profile_id) ?? null;
    }
    return null;
  }, [savedAi, profiles, targetNode]);

  const modelNodeId =
    selectedProfile?.default_node_id && nodes.some((n) => n.id === selectedProfile.default_node_id)
      ? selectedProfile.default_node_id
      : targetNode?.id;

  const loadModels = useCallback(async () => {
    if (!online || !modelNodeId || !selectedProfile?.provider) {
      modelReq.current++;
      setLoadingModels(false);
      setModels([]);
      setModelsFailed(false);
      return;
    }
    const id = ++modelReq.current;
    setLoadingModels(true);
    setModelsFailed(false);
    try {
      const res = await api.listProviderModels(modelNodeId, selectedProfile.provider);
      if (id !== modelReq.current) return;
      setModels(res.models ?? []);
    } catch {
      if (id !== modelReq.current) return;
      setModelsFailed(true);
      setModels([]);
    } finally {
      if (id === modelReq.current) setLoadingModels(false);
    }
  }, [online, modelNodeId, selectedProfile?.provider]);

  useEffect(() => {
    if (!active) return;
    void loadModels();
    return () => {
      modelReq.current++;
      setLoadingModels(false);
    };
  }, [active, loadModels]);

  const provider = selectedProfile?.provider ?? "";
  const savedModel = activeConfig?.live_computer_use_model ?? "";
  const currentModel = savedModel && provider ? baseModel(provider, savedModel) : savedModel;
  const direct = savedAi === DIRECT_AI;
  const entries = useMemo(() => {
    if (direct) {
      return [...new Set([...DIRECT_MODELS, ...(currentModel ? [currentModel] : [])])].map((id) => ({
        id,
        label: id,
        hint: "",
        older: false,
      }));
    }
    const list = [...(currentModel ? [currentModel] : []), ...models];
    return provider ? modelEntries(provider, list) : [];
  }, [direct, provider, currentModel, models]);
  const newer = entries.filter((e) => !e.older);
  const older = entries.filter((e) => e.older);
  const modelKnown = !currentModel || entries.some((e) => e.id === currentModel);

  const aiKnown = !savedAi || direct || profiles.some((p) => p.id === savedAi);
  const disabled = !online || !activeConfig || saving;

  const hubSummary = useMemo(() => {
    const aiName = config?.live_computer_use_ai === DIRECT_AI
      ? DIRECT_LABEL
      : config?.live_computer_use_ai
      ? (profiles.find((p) => p.id === config.live_computer_use_ai)?.name ?? config.live_computer_use_ai)
      : "노드 기본 AI";
    const modelName = config?.live_computer_use_model || "기본 모델";
    const effortLabel =
      EFFORT_OPTIONS.find(([v]) => v === (config?.live_computer_use_effort ?? ""))?.[1] ?? "기본";
    return `허브: ${aiName} · ${modelName} · 추론 ${effortLabel}`;
  }, [config, profiles]);

  const modelHint = direct
    ? "설정 → 음성에 저장한 Gemini API 키로 직접 호출합니다."
    : modelsFailed
    ? "CLI에서 모델 목록을 불러오지 못했습니다. 새로고침을 눌러 다시 시도하세요."
    : selectedProfile
      ? !savedAi && !selected
        ? `${targetNode?.name ?? "메인 호스트"}의 기본 AI(${selectedProfile.name}) 기준 목록입니다. 실행 시 각 노드의 기본 AI를 따릅니다.`
        : `${selectedProfile.name} CLI에서 불러온 모델 목록입니다.`
      : "AI를 선택하거나 기본 AI가 지정되어 있으면 모델 목록을 불러옵니다.";

  return (
    <>
      <Card title="AI 커서" hint="AI가 이 컴퓨터를 조작할 때 가상 커서와 키 입력을 화면에 보여 줍니다." keywords="포인터 마우스 키보드 cursor pointer 클로버">
        <Row title="AI 커서 표시">
          <Switch label="AI 커서 표시" checked={pointerEnabled} onChange={(pointerEnabled) => setPreferences({ pointerEnabled })} />
        </Row>
        <Row title="커서 모양">
          <Segmented
            label="커서 모양"
            value={pointerShape}
            disabled={!pointerEnabled}
            options={POINTER_SHAPES.map((shape) => [shape, SHAPE_LABELS[shape]] as const)}
            onChange={(pointerShape) => setPreferences({ pointerShape })}
          />
        </Row>
        {isTauri() && (
          <Row
            title="커서 확인"
            hint={
              testError ? (
                <span role="alert" className="selectable text-danger">
                  {testError}
                </span>
              ) : (
                "이 컴퓨터 화면 가운데에 커서를 잠깐 표시합니다."
              )
            }
          >
            <button
              type="button"
              onClick={() => void testPointer()}
              className="rounded-md border border-line px-3 py-1.5 text-xs text-muted hover:bg-raised hover:text-text"
            >
              테스트 커서 보기
            </button>
          </Row>
        )}
      </Card>
      <Card
        title="허용할 컴퓨터"
        keywords="gui 화면 마우스 키보드 computer use"
        hint={`켜면 AI가 그 컴퓨터의 화면을 보고 마우스와 키보드를 조작합니다.${headless.length > 0 ? ` 화면이 없어 표시하지 않는 서버: ${headless.join(", ")}` : ""}`}
      >
        {machines.length === 0 ? (
          <Empty>{online ? "화면이 있는 서버가 없습니다." : "서버에 연결되면 표시됩니다."}</Empty>
        ) : (
          machines.map((node) => (
            <Row
              key={node.id}
              title={node.name}
              hint={
                <>
                  {OS_NAMES[node.os]}
                  {node.is_main_host && " · Main Host"}
                  {node.mode === "offline" && " · 오프라인"}
                  {errors[node.id] && (
                    <span role="alert" className="selectable block text-danger">
                      {errors[node.id]}
                    </span>
                  )}
                </>
              }
            >
              <Switch
                label={`${node.name} 컴퓨터 사용`}
                checked={node.computer_use_enabled ?? false}
                disabled={!online || pending.has(node.id)}
                onChange={(enabled) => void toggle(node.id, enabled)}
              />
            </Row>
          ))
        )}
      </Card>

      <Card
        title="실행 AI 및 모델"
        keywords="ai 모델 추론 강도 effort model cli 음성 라이브 서버 노드 허브 기본값"
        hint="라이브 통화에서 컴퓨터 작업(CLI·브라우저·GUI)을 맡길 기본 AI, 모델, 추론 강도입니다. 별도 노드를 말하지 않으면 현재 사용 중인 노드에서 실행합니다."
      >
        {(selected ? nodeError : cfgError) && (
          <p role="alert" className="selectable px-3 py-2 text-xs text-danger">
            {selected ? nodeError : cfgError}
          </p>
        )}
        {others.length > 0 && (
          <Row title="서버" hint="허브 설정이 다른 서버의 기본값입니다.">
            <select
              aria-label="컴퓨터 유즈 설정 서버"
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
        {selected && !nodeConfig ? (
          <Empty>{online ? "불러오는 중…" : "서버에 연결되면 표시됩니다."}</Empty>
        ) : (
          <>
            {selected && nodeConfig && (
              <Row
                title="허브 기본값 사용"
                hint={inherits ? hubSummary : "이 서버만의 라이브 통화·컴퓨터 유즈 설정을 사용합니다."}
              >
                <Switch
                  label="허브 기본값 사용"
                  checked={inherits}
                  disabled={disabled}
                  onChange={(use) => void update({ live_override: !use })}
                />
              </Row>
            )}
            {!inherits && (
              <>
                <Row title="실행 AI" hint="비워 두면 작업할 노드의 기본 AI를 사용합니다.">
                  <select
                    aria-label="컴퓨터 유즈 실행 AI"
                    value={savedAi}
                    disabled={disabled}
                    onChange={(e) =>
                      void update({ live_computer_use_ai: e.target.value, live_computer_use_model: "" })
                    }
                    className={`${FIELD} max-w-64`}
                  >
                    <option value="">현재 노드의 기본 AI</option>
                    <option value={DIRECT_AI}>{DIRECT_LABEL}</option>
                    {profiles.map((profile) => (
                      <option key={profile.id} value={profile.id}>
                        {profile.name} ({profile.provider})
                      </option>
                    ))}
                    {!aiKnown && <option value={savedAi}>{savedAi}</option>}
                  </select>
                </Row>

                <Row title="모델" hint={modelHint}>
                  <div className="flex items-center gap-1.5">
                    <select
                      aria-label="컴퓨터 유즈 모델"
                      value={currentModel}
                      disabled={disabled || (!direct && !selectedProfile && !currentModel)}
                      onChange={(e) => void update({ live_computer_use_model: e.target.value })}
                      className={`${FIELD} max-w-64`}
                    >
                      <option value="">{direct ? `기본 모델 (${DIRECT_DEFAULT_MODEL})` : "기본 모델"}</option>
                      {newer.map((e) => (
                        <option key={e.id} value={e.id}>
                          {e.label}
                          {e.hint ? ` — ${e.hint}` : ""}
                        </option>
                      ))}
                      {older.length > 0 && (
                        <optgroup label="이전 모델">
                          {older.map((e) => (
                            <option key={e.id} value={e.id}>
                              {e.label}
                            </option>
                          ))}
                        </optgroup>
                      )}
                      {!modelKnown && <option value={currentModel}>{currentModel}</option>}
                    </select>
                    {!direct && <button
                      type="button"
                      onClick={() => void loadModels()}
                      disabled={loadingModels || !online || !selectedProfile}
                      aria-label="모델 목록 새로고침"
                      title="모델 목록 새로고침"
                      className="grid size-8 shrink-0 place-items-center rounded-md border border-line text-muted hover:bg-raised hover:text-text disabled:opacity-50"
                    >
                      <span aria-hidden className={loadingModels ? "animate-spin" : ""}>
                        ↻
                      </span>
                    </button>}
                  </div>
                </Row>

                <Row title="추론 강도" hint={direct ? "Gemini 직접 실행에는 적용되지 않습니다." : "빠른 화면·CLI 작업에는 낮음(low)을 권장합니다."}>
                  <Segmented
                    label="컴퓨터 유즈 추론 강도"
                    value={activeConfig?.live_computer_use_effort ?? ""}
                    options={EFFORT_OPTIONS}
                    disabled={disabled || direct}
                    onChange={(effort) => void update({ live_computer_use_effort: effort })}
                  />
                </Row>
              </>
            )}
          </>
        )}
      </Card>

      <Card title="kame computer" keywords="터미널 명령 cli 가이드" hint="터미널이나 AI CLI에서 같은 기능을 명령으로 사용합니다.">
        <Guide
          commands={[
            ["kame computer screenshot", "화면을 JPEG/PNG로 저장"],
            ["kame computer windows", "열린 창 목록"],
            ["kame computer click 640 400", "좌표 클릭"],
            ['kame computer type "안녕하세요"', "글자 입력"],
            ["kame computer hotkey cmd shift t", "단축키 입력"],
            ["kame computer --node 노드 screenshot", "다른 서버에서 실행"],
          ]}
        />
      </Card>
    </>
  );
}
