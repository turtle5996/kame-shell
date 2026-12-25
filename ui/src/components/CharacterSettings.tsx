import { invoke, isTauri } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../api";
import { captureAvatar } from "../avatarSnapshot";
import {
  type CharacterEntry,
  type CharacterLibrary,
  characterAssetUrl,
  deleteCharacter,
  importImageFile,
  importLive2DFolder,
  listCharacters,
  removeCubismCore,
  setCubismCore,
} from "../characterStore";
import { type AvatarKind, DEFAULT_OVERLAY_SHORTCUT, eventToShortcut, formatShortcut } from "../overlayProtocol";
import { MAX_OVERLAY_SCALE, MIN_OVERLAY_SCALE, setPreferences, usePreferences } from "../preferences";
import type { VoiceSettings } from "../types";
import { Block, BUTTON, Card, FIELD, type Outcome, OutcomeText, PRIMARY, Row, Switch, useJob } from "./SettingsParts";

const MAX_AVATAR_BYTES = 2 * 1024 * 1024;
const IMAGE_TYPES = ["image/png", "image/gif", "image/webp"];
const IMAGE_EXT = /\.(png|gif|webp)$/i;

const PERSONA_PRESETS = [
  {
    label: "기본 비서",
    persona: "",
  },
  {
    label: "친근한 친구",
    persona: "오래 알고 지낸 편한 친구처럼 자연스러운 반말로 짧고 가볍게 말한다. 너무 오글거리거나 과장하지 않는다.",
  },
  {
    label: "쿨한 전문가",
    persona: "차분하고 간결한 존댓말을 쓴다. 군더더기 없이 핵심만 정확하게 짚어 준다.",
  },
  {
    label: "다정한 조수",
    persona: "따뜻하고 상냥한 존댓말로 다정하게 응대한다. 사용자가 지쳐 보이면 짧게 응원도 건넨다.",
  },
] as const;

function formatBytes(n: number): string {
  if (n < 1024) return `${n}B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(0)}KB`;
  return `${(n / 1024 / 1024).toFixed(1)}MB`;
}

/** A character that was just chosen; `src` is empty for the orb. */
interface PickedAvatar {
  src: string;
  kind: AvatarKind;
}

/** Name, personality and looks, injected into live voice calls. */
function PersonaCard({ online, active, picked }: { online: boolean; active: boolean; picked: PickedAvatar | null }) {
  const { overlayAvatar, overlayAvatarKind } = usePreferences();
  const [name, setName] = useState("");
  const [persona, setPersona] = useState("");
  const [savedName, setSavedName] = useState("");
  const [savedPersona, setSavedPersona] = useState("");
  const [appearance, setAppearance] = useState("");
  const [savedAppearance, setSavedAppearance] = useState("");
  // False with a server that does not know it.
  const [knowsAppearance, setKnowsAppearance] = useState(false);
  // Unset with a server that does not know it.
  const [output, setOutput] = useState<VoiceSettings["live_output"]>();
  const [browserTts, setBrowserTts] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const [loadError, setLoadError] = useState("");
  const saving = useJob();
  const [analyzing, setAnalyzing] = useState(false);
  const [analysis, setAnalysis] = useState<Outcome>();
  const analysisRun = useRef(0);

  const applyAppearance = ({ live_character_appearance: next }: VoiceSettings) => {
    setAppearance(next ?? "");
    setSavedAppearance(next ?? "");
    setKnowsAppearance(next !== undefined);
  };

  const apply = (settings: VoiceSettings) => {
    const nextName = settings.live_character_name ?? "";
    const nextPersona = settings.live_character_persona ?? "";
    setName(nextName);
    setPersona(nextPersona);
    setSavedName(nextName);
    setSavedPersona(nextPersona);
    applyAppearance(settings);
    setOutput(settings.live_output);
    setBrowserTts(settings.tts_backend === "browser");
    setLoaded(true);
    setLoadError("");
  };

  useEffect(() => {
    if (!active || !online) return;
    let alive = true;
    api.voiceSettings().then(
      (s) => {
        if (alive) apply(s);
      },
      (err: unknown) => {
        if (alive) setLoadError(err instanceof Error ? err.message : String(err));
      },
    );
    return () => {
      alive = false;
    };
  }, [active, online]);

  const dirty = name !== savedName || persona !== savedPersona || appearance !== savedAppearance;
  const busy = saving.working !== undefined || analyzing;

  const save = () => {
    void saving.run("save", async () => {
      const saved = await api.saveVoiceSettings({
        live_character_name: name.trim(),
        live_character_persona: persona.trim(),
        ...(knowsAppearance && { live_character_appearance: appearance.trim() }),
      });
      apply(saved);
    });
  };

  /** Looks at the character and saves what it sees, leaving the other fields as they are. */
  const analyze = async ({ src, kind }: PickedAvatar) => {
    const id = ++analysisRun.current;
    const current = () => analysisRun.current === id;
    setAnalyzing(true);
    setAnalysis(undefined);
    try {
      let live_character_appearance = "";
      if (src) {
        const { mimeType, data } = await captureAvatar(src, kind);
        if (!current()) return;
        live_character_appearance = (await api.describeAvatar(mimeType, data)).description;
        // Another character was chosen meanwhile.
        if (!current()) return;
      }
      const saved = await api.saveVoiceSettings({ live_character_appearance });
      if (!current()) return;
      applyAppearance(saved);
      if (src) setAnalysis({ ok: true, message: "외형을 분석해 저장했습니다. 다음 통화부터 적용됩니다." });
    } catch (err) {
      if (!current()) return;
      const reason = err instanceof Error ? err.message : String(err);
      setAnalysis({ ok: false, message: `외형을 분석하지 못해 이전 설명을 그대로 둡니다: ${reason}` });
    } finally {
      if (current()) setAnalyzing(false);
    }
  };

  const handled = useRef(picked);
  useEffect(() => {
    if (!picked || picked === handled.current) return;
    handled.current = picked;
    if (online && knowsAppearance) void analyze(picked);
  }, [picked, online, knowsAppearance]);

  // Saved at once, leaving what is typed below as it is.
  const saveOutput = (live_output: VoiceSettings["live_output"]) => {
    void saving.run("save", async () => {
      setOutput((await api.saveVoiceSettings({ live_output })).live_output);
    });
  };

  return (
    <Card
      title="성격 · 말투"
      hint="실시간 음성 통화에서 캐릭터가 어떻게 말할지 정합니다. 다음 통화부터 적용됩니다."
      keywords="성격 말투 페르소나 프롬프트 이름 캐릭터 통화 목소리 TTS"
    >
      <Row
        title="캐릭터 이름"
        hint="비워 두면 기본 kame-shell 음성 비서로 동작합니다."
      >
        <div className="w-52 shrink-0">
          <input
            type="text"
            className={FIELD}
            placeholder="예: 카메"
            value={name}
            disabled={!online || !loaded || busy}
            onChange={(e) => setName(e.target.value)}
          />
        </div>
      </Row>
      <Row
        title="통화 목소리"
        hint={
          browserTts
            ? "음성 설정의 TTS가 '브라우저'라서 통화에는 쓸 수 없습니다. 다른 TTS 엔진을 고르면 선택할 수 있습니다."
            : "'TTS 설정 사용'은 음성 설정의 TTS 엔진·목소리·속도로 말합니다. Gemini Live에서만, 다음 통화부터 적용됩니다."
        }
      >
        <div className="w-52 shrink-0">
          <select
            aria-label="통화 목소리"
            className={FIELD}
            value={output ?? "model"}
            disabled={!online || !output || busy}
            onChange={(e) => saveOutput(e.target.value as VoiceSettings["live_output"])}
          >
            <option value="model">모델 기본 목소리</option>
            <option value="tts" disabled={browserTts}>
              TTS 설정 사용
            </option>
          </select>
        </div>
      </Row>
      <Block>
        <div className="mb-2">
          <div className="font-medium">성격 및 말투</div>
          <div className="mt-0.5 text-xs break-words text-muted">
            {loadError ? (
              <span className="text-danger">설정을 불러오지 못했습니다: {loadError}</span>
            ) : (
              "반말/존댓말, 말버릇, 반응 스타일 등을 자유롭게 적어 주세요. 도구 사용·안전 규칙은 그대로 유지됩니다."
            )}
          </div>
        </div>
        <div className="flex flex-wrap gap-1.5 pb-2">
          {PERSONA_PRESETS.map((preset) => {
            const on = persona.trim() === preset.persona;
            return (
              <button
                key={preset.label}
                type="button"
                aria-pressed={on}
                disabled={!online || !loaded || busy}
                className={`${BUTTON} ${on ? "border-shell text-shell" : ""}`}
                onClick={() => setPersona(preset.persona)}
              >
                {preset.label}
              </button>
            );
          })}
        </div>
        <textarea
          rows={4}
          className={`${FIELD} w-full resize-y`}
          placeholder="예: 친근한 반말로 짧고 밝게 대답한다. 작업을 마쳤을 때는 가볍게 수고했다고 덧붙인다."
          value={persona}
          disabled={!online || !loaded || busy}
          onChange={(e) => setPersona(e.target.value)}
        />
        <div className="mt-4 mb-2 flex items-start justify-between gap-2">
          <div className="min-w-0">
            <label htmlFor="character-appearance" className="font-medium">
              캐릭터 외형 설명
            </label>
            <div className="mt-0.5 text-xs break-words text-muted">
              {loaded && !knowsAppearance
                ? "서버를 업데이트하면 사용할 수 있습니다."
                : "AI가 화면 속 자기 모습을 알 수 있도록 통화에 함께 전달합니다. 자동 분석은 캐릭터 이미지를 Gemini로 보냅니다."}
            </div>
          </div>
          <button
            type="button"
            className={`${BUTTON} shrink-0`}
            disabled={!online || !loaded || !knowsAppearance || busy || !overlayAvatar}
            title={overlayAvatar ? undefined : "먼저 캐릭터를 선택하세요."}
            onClick={() => void analyze({ src: overlayAvatar, kind: overlayAvatarKind || "image" })}
          >
            {analyzing ? "분석 중…" : "외형 자동 분석"}
          </button>
        </div>
        <textarea
          id="character-appearance"
          rows={3}
          className={`${FIELD} w-full resize-y`}
          placeholder="예: 은발 단발머리에 파란 눈, 흰 후드티를 입은 차분한 분위기의 캐릭터."
          value={appearance}
          disabled={!online || !loaded || !knowsAppearance || busy}
          onChange={(e) => setAppearance(e.target.value)}
        />
        {analyzing ? (
          <p role="status" className="mt-1 text-xs text-muted">캐릭터 외형을 분석하는 중…</p>
        ) : (
          analysis && <OutcomeText outcome={analysis} className="mt-1" />
        )}
        <div className="mt-2 flex items-center justify-between gap-2">
          <div className="min-h-5 text-xs">
            {saving.outcome ? (
              <OutcomeText outcome={saving.outcome} />
            ) : dirty ? (
              <span className="text-muted">저장되지 않은 변경 사항이 있습니다.</span>
            ) : null}
          </div>
          <div className="flex items-center gap-2">
            {(name || persona || appearance) && (
              <button
                type="button"
                className={BUTTON}
                disabled={!online || !loaded || busy}
                onClick={() => {
                  setName("");
                  setPersona("");
                  setAppearance("");
                }}
              >
                기본값으로
              </button>
            )}
            <button
              type="button"
              className={PRIMARY}
              disabled={!online || !loaded || busy || !dirty}
              onClick={save}
            >
              {saving.working !== undefined ? "저장 중…" : "저장"}
            </button>
          </div>
        </div>
      </Block>
    </Card>
  );
}

/** Characters saved in the app's data folder, with no size limit. */
function CharacterLibraryRows({ onPick }: { onPick: (picked: PickedAvatar) => void }) {
  const { overlayAvatarId, overlayAvatarKind, overlayAvatar } = usePreferences();
  const [library, setLibrary] = useState<CharacterLibrary | null>(null);
  const [busy, setBusy] = useState("");
  const [error, setError] = useState("");
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);

  const refresh = useCallback(
    () =>
      listCharacters().then(setLibrary, (err: unknown) => {
        setError(`캐릭터 목록을 불러오지 못했습니다: ${String(err)}`);
      }),
    [],
  );
  useEffect(() => void refresh(), [refresh]);

  const select = (item: CharacterEntry | null) => {
    if ((item?.id ?? "") === overlayAvatarId && (item || !overlayAvatar)) return;
    setPreferences(
      item
        ? { overlayAvatar: characterAssetUrl(item), overlayAvatarKind: item.kind, overlayAvatarId: item.id }
        : { overlayAvatar: "", overlayAvatarKind: "", overlayAvatarId: "" },
    );
    onPick(item ? { src: characterAssetUrl(item), kind: item.kind } : { src: "", kind: "image" });
  };

  const job = async (label: string, work: () => Promise<unknown>) => {
    setError("");
    setBusy(label);
    try {
      await work();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy("");
      void refresh();
    }
  };

  const addImage = (file: File | undefined) => {
    if (!file) return;
    if (!IMAGE_TYPES.includes(file.type) && !IMAGE_EXT.test(file.name)) return setError("PNG, GIF, WebP 이미지만 쓸 수 있습니다.");
    void job("이미지를 저장하는 중…", async () => select(await importImageFile(file)));
  };

  const addLive2D = (files: FileList | null) => {
    if (!files?.length) return;
    const list = Array.from(files);
    void job("Live2D 모델을 저장하는 중…", async () =>
      select(await importLive2DFolder(list, (done, total) => setBusy(`Live2D 모델을 저장하는 중… (${done}/${total})`))),
    );
  };

  const remove = (item: CharacterEntry) => {
    setConfirmDeleteId(null);
    void job("삭제하는 중…", async () => {
      await deleteCharacter(item.id);
      if (overlayAvatarId === item.id) select(null);
    });
  };

  const pickCore = (file: File | undefined) => {
    if (!file) return;
    if (!/\.js$/i.test(file.name)) return setError("live2dcubismcore.min.js 파일을 선택하세요.");
    void job("Cubism Core를 등록하는 중…", () => setCubismCore(file));
  };

  const hasCore = library?.hasCubismCore ?? false;
  const items = library?.items ?? [];
  const legacy = !overlayAvatarId && overlayAvatar.startsWith("data:image/");
  const choose = `${BUTTON} flex items-center gap-2`;
  const chosen = "border-shell text-text";

  return (
    <>
      <Row
        title="Live2D Cubism Core"
        hint={
          <>
            {hasCore ? "등록됨. " : "등록되지 않음. "}
            라이선스 정책상 앱에 내장하지 않으므로, Live2D 공식 사이트에서 받은 Cubism SDK for Web의 live2dcubismcore.min.js를 직접 등록하세요.
          </>
        }
      >
        <div className="flex items-center gap-2">
          <label className={`${BUTTON} cursor-pointer`}>
            {hasCore ? "다시 등록" : "live2dcubismcore.min.js 등록"}
            <input
              type="file"
              accept=".js,text/javascript,application/javascript"
              className="hidden"
              disabled={!!busy}
              onChange={(e) => {
                pickCore(e.target.files?.[0]);
                e.target.value = "";
              }}
            />
          </label>
          {hasCore && (
            <button type="button" className={BUTTON} disabled={!!busy} onClick={() => void job("Cubism Core를 지우는 중…", removeCubismCore)}>
              제거
            </button>
          )}
        </div>
      </Row>
      <Row
        title="캐릭터 외형"
        hint={
          error ? (
            <span className="text-danger">{error}</span>
          ) : busy ? (
            busy
          ) : (
            "기본 파란 오브 대신 2D 이미지(PNG·GIF·WebP, 크기 제한 없음)나 Live2D(Cubism 4) 모델 폴더를 보여줍니다."
          )
        }
      >
        <div className="flex items-center gap-2">
          <label className={`${BUTTON} cursor-pointer`}>
            이미지 등록
            <input
              type="file"
              accept="image/png,image/gif,image/webp"
              className="hidden"
              disabled={!!busy}
              onChange={(e) => {
                addImage(e.target.files?.[0]);
                e.target.value = "";
              }}
            />
          </label>
          <label className={`${BUTTON} cursor-pointer`}>
            Live2D 폴더 등록
            <input
              type="file"
              className="hidden"
              disabled={!!busy}
              {...({ webkitdirectory: "", directory: "" } as Record<string, string>)}
              multiple
              onChange={(e) => {
                addLive2D(e.target.files);
                e.target.value = "";
              }}
            />
          </label>
        </div>
      </Row>
      <div className="flex flex-col gap-1.5 py-2">
        <div className="flex items-center gap-2">
          <button
            type="button"
            className={`${choose} flex-1 ${!overlayAvatar ? chosen : ""}`}
            aria-pressed={!overlayAvatar}
            onClick={() => select(null)}
          >
            <span className="size-8 shrink-0 rounded-full bg-[radial-gradient(circle,rgba(150,210,255,0.9),rgba(90,170,255,0.25)_60%,transparent)]" />
            <span className="flex-1 text-left">기본 파란 오브</span>
          </button>
        </div>
        {legacy && (
          <div className="flex items-center gap-2">
            <button type="button" className={`${choose} flex-1 ${chosen}`} aria-pressed>
              <img src={overlayAvatar} alt="" className="size-8 shrink-0 rounded-full object-cover" />
              <span className="flex-1 text-left">이전에 등록한 이미지</span>
            </button>
          </div>
        )}
        {items.map((item) => {
          const on = overlayAvatarId === item.id;
          return (
            <div key={item.id} className="flex items-center gap-2">
              <button type="button" className={`${choose} min-w-0 flex-1 ${on ? chosen : ""}`} aria-pressed={on} onClick={() => select(item)}>
                {item.kind === "image" ? (
                  <img src={characterAssetUrl(item)} alt="" className="size-8 shrink-0 rounded-full object-cover" />
                ) : (
                  <span className="grid size-8 shrink-0 place-items-center rounded-full bg-white/10 text-[10px] font-semibold">L2D</span>
                )}
                <span className="min-w-0 flex-1 truncate text-left">{item.name}</span>
                <span className="text-xs text-muted">
                  {item.kind === "live2d" ? "Live2D · " : "이미지 · "}
                  {formatBytes(item.sizeBytes)}
                </span>
              </button>
              {confirmDeleteId === item.id ? (
                <>
                  <button
                    type="button"
                    className={`${BUTTON} border-danger/60 text-danger`}
                    disabled={!!busy}
                    onClick={() => remove(item)}
                  >
                    확인
                  </button>
                  <button type="button" className={BUTTON} disabled={!!busy} onClick={() => setConfirmDeleteId(null)}>
                    취소
                  </button>
                </>
              ) : (
                <button type="button" className={BUTTON} disabled={!!busy} onClick={() => setConfirmDeleteId(item.id)}>
                  삭제
                </button>
              )}
            </div>
          );
        })}
        {overlayAvatarKind === "live2d" && library && !hasCore && (
          <p className="text-xs text-danger">Cubism Core를 등록해야 Live2D 캐릭터가 보입니다. 등록 전에는 파란 오브로 표시됩니다.</p>
        )}
      </div>
    </>
  );
}

/** The floating mini window and its Live2D / image character. */
function OverlayCard({ onPick }: { onPick: (picked: PickedAvatar) => void }) {
  const { overlayEnabled, overlayAutoCall, overlayShortcut, overlayAvatar, overlayOpacity, overlayScale, overlayFraming } = usePreferences();
  const [recording, setRecording] = useState(false);
  const [error, setError] = useState("");
  const [avatarError, setAvatarError] = useState("");
  const tauri = isTauri();
  useEffect(() => {
    if (!recording) return;
    const onKey = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") return setRecording(false);
      const next = eventToShortcut(e);
      if (!next) return;
      setRecording(false);
      setError("");
      if (!tauri) return setPreferences({ overlayShortcut: next });
      invoke("overlay_set_shortcut", { shortcut: next, enabled: overlayEnabled }).then(
        () => setPreferences({ overlayShortcut: next }),
        (err: unknown) => setError(String(err)),
      );
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [recording, overlayEnabled, tauri]);

  const reset = () => {
    setError("");
    setPreferences({ overlayShortcut: DEFAULT_OVERLAY_SHORTCUT });
    if (tauri) {
      invoke("overlay_set_shortcut", { shortcut: DEFAULT_OVERLAY_SHORTCUT, enabled: overlayEnabled }).catch((err: unknown) =>
        setError(String(err)),
      );
    }
  };

  const pickAvatar = (file: File | undefined) => {
    setAvatarError("");
    if (!file) return;
    if (!IMAGE_TYPES.includes(file.type)) return setAvatarError("PNG, GIF, WebP 이미지만 쓸 수 있습니다.");
    if (file.size > MAX_AVATAR_BYTES) return setAvatarError("2MB 이하의 이미지만 쓸 수 있습니다.");
    const reader = new FileReader();
    reader.onload = () => {
      const src = String(reader.result);
      setPreferences({ overlayAvatar: src, overlayAvatarKind: "image", overlayAvatarId: "" });
      onPick({ src, kind: "image" });
    };
    reader.onerror = () => setAvatarError("이미지를 읽지 못했습니다.");
    reader.readAsDataURL(file);
  };

  return (
    <Card title="화면 위 미니 창 · Live2D" hint="다른 창 위에 떠 있는 작은 캐릭터 창입니다." keywords="오버레이 overlay 단축키 캐릭터 아바타 오브 live2d 라투디">
      <Row title="단축키로 미니 창 호출">
        <Switch
          label="단축키로 미니 창 호출"
          checked={overlayEnabled}
          onChange={(overlayEnabled) => setPreferences({ overlayEnabled })}
        />
      </Row>
      <Row title="열 때 자동으로 라이브 통화 시작" hint="단축키나 버튼으로 미니 창이 켜지면 바로 라이브 통화를 시작합니다.">
        <Switch
          label="열 때 자동으로 라이브 통화 시작"
          checked={overlayAutoCall}
          onChange={(overlayAutoCall) => setPreferences({ overlayAutoCall })}
        />
      </Row>
      {tauri && (
        <Row title="미니 창" hint="지금 바로 열거나 숨깁니다.">
          <button type="button" className={BUTTON} onClick={() => void invoke("overlay_toggle").catch((e) => setError(String(e)))}>
            미니 창 열기 / 숨기기
          </button>
        </Row>
      )}
      <Row title="호출 단축키" hint={error ? <span className="text-danger">{error}</span> : "누른 뒤 원하는 키 조합을 입력하세요. Esc로 취소합니다."}>
        <div className="flex items-center gap-2">
          <button type="button" className={BUTTON} onClick={() => setRecording((r) => !r)} aria-pressed={recording}>
            {recording ? "키를 누르세요…" : formatShortcut(overlayShortcut)}
          </button>
          <button type="button" className={BUTTON} disabled={overlayShortcut === DEFAULT_OVERLAY_SHORTCUT} onClick={reset}>
            기본값
          </button>
        </div>
      </Row>
      <Row title="배경 투명도" hint="미니 창 배경의 불투명도를 조절합니다. 낮추면 캐릭터만 남길 수 있습니다.">
        <div className="flex w-52 shrink-0 items-center gap-3">
          <input
            type="range"
            aria-label="배경 투명도"
            aria-valuetext={`${Math.round(overlayOpacity * 100)}%`}
            min={0}
            max={100}
            step={5}
            value={Math.round(overlayOpacity * 100)}
            onChange={(e) => setPreferences({ overlayOpacity: Number(e.target.value) / 100 })}
            className="min-w-0 flex-1 accent-shell"
          />
          <output className="w-10 text-right font-semibold tabular-nums">{Math.round(overlayOpacity * 100)}%</output>
        </div>
      </Row>
      <Row title="표시 영역" hint="미니 창에서 캐릭터를 전신으로 보여줄지, 얼굴·상반신만 보여줄지 고릅니다.">
        <div className="flex shrink-0 gap-1" role="group" aria-label="표시 영역">
          {([["full", "전신"], ["bust", "얼굴·상반신"]] as const).map(([value, label]) => (
            <button
              key={value}
              type="button"
              aria-pressed={overlayFraming === value}
              className={`${BUTTON} ${overlayFraming === value ? "border-shell text-shell" : ""}`}
              onClick={() => setPreferences({ overlayFraming: value })}
            >
              {label}
            </button>
          ))}
        </div>
      </Row>
      <Row title="미니 창 크기" hint="미니 창과 캐릭터의 크기를 조절합니다. 창 오른쪽 아래 모서리를 드래그해도 바꿀 수 있습니다.">
        <div className="flex w-52 shrink-0 items-center gap-3">
          <input
            type="range"
            aria-label="미니 창 크기"
            aria-valuetext={`${Math.round(overlayScale * 100)}%`}
            min={MIN_OVERLAY_SCALE * 100}
            max={MAX_OVERLAY_SCALE * 100}
            step={10}
            value={Math.round(overlayScale * 100)}
            onChange={(e) => setPreferences({ overlayScale: Number(e.target.value) / 100 })}
            className="min-w-0 flex-1 accent-shell"
          />
          <output className="w-12 text-right font-semibold tabular-nums">{Math.round(overlayScale * 100)}%</output>
        </div>
      </Row>
      {tauri ? (
        <CharacterLibraryRows onPick={onPick} />
      ) : (
        <Row
          title="캐릭터 외형"
          hint={avatarError ? <span className="text-danger">{avatarError}</span> : "기본 파란 오브 대신 2D 캐릭터 이미지(PNG·GIF·WebP, 2MB 이하)를 보여줍니다."}
        >
          <div className="flex items-center gap-2">
            {overlayAvatar && <img src={overlayAvatar} alt="캐릭터 미리보기" className="size-10 rounded-full border border-line object-cover" />}
            <label className={`${BUTTON} cursor-pointer`}>
              이미지 등록
              <input
                type="file"
                accept="image/png,image/gif,image/webp"
                className="hidden"
                onChange={(e) => {
                  pickAvatar(e.target.files?.[0]);
                  e.target.value = "";
                }}
              />
            </label>
            {overlayAvatar && (
              <button
                type="button"
                className={BUTTON}
                onClick={() => {
                  setPreferences({ overlayAvatar: "", overlayAvatarKind: "", overlayAvatarId: "" });
                  onPick({ src: "", kind: "image" });
                }}
              >
                기본 오브로 되돌리기
              </button>
            )}
          </div>
        </Row>
      )}
    </Card>
  );
}

interface Props {
  online: boolean;
  active: boolean;
}

export function CharacterSettings({ online, active }: Props) {
  const [picked, setPicked] = useState<PickedAvatar | null>(null);
  return (
    <>
      <PersonaCard online={online} active={active} picked={picked} />
      <OverlayCard onPick={setPicked} />
    </>
  );
}
