import { type ChangeEvent, type DragEvent, useEffect, useMemo, useRef, useState } from "react";
import { api } from "../api";
import type { VoiceInfo } from "../types";
import { playThroughSpeaker } from "../useVoice";
import { isKorean } from "../voices";
import { MicIcon, SparklesIcon, TrashIcon, VolumeIcon } from "./Icons";
import {
  Block,
  BUTTON,
  Card,
  Empty,
  FIELD,
  OutcomeText,
  PRIMARY,
  Segmented,
  useJob,
} from "./SettingsParts";

type Filter = "all" | "cloned" | "ko" | "other";

const FILTERS: readonly (readonly [Filter, string])[] = [
  ["all", "전체"],
  ["cloned", "내 복제 음성"],
  ["ko", "한국어"],
  ["other", "그 외"],
];

const CLONE_LANGUAGES = [
  ["ko", "한국어"],
  ["en", "영어"],
  ["auto", "자동"],
] as const;

const LANG_LABELS: Record<string, string> = {
  ko: "한국어",
  en: "영어",
  ja: "일본어",
  zh: "중국어",
  fr: "프랑스어",
  de: "독일어",
  es: "스페인어",
  it: "이탈리아어",
  pt: "포르투갈어",
  hi: "힌디어",
  te: "텔루구어",
  multi: "다국어",
};

const formatLang = (code: string) => LANG_LABELS[code.toLowerCase()] ?? (code || "기타");

const formatSeconds = (sec: number) =>
  `${Math.floor(sec / 60)}:${String(sec % 60).padStart(2, "0")}`;

function fileToBase64(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const result = String(reader.result ?? "");
      const idx = result.indexOf(",");
      resolve(idx >= 0 ? result.slice(idx + 1) : result);
    };
    reader.onerror = () => reject(new Error("오디오 파일을 읽지 못했습니다."));
    reader.readAsDataURL(blob);
  });
}

interface Props {
  voices: VoiceInfo[];
  selectedId: string;
  disabled: boolean;
  online: boolean;
  canClone: boolean;
  onSelect: (id: string) => void;
  onRefresh: () => Promise<void> | void;
}

export function VoiceManager({
  voices,
  selectedId,
  disabled,
  online,
  canClone,
  onSelect,
  onRefresh,
}: Props) {
  const [filter, setFilter] = useState<Filter>("all");
  const [query, setQuery] = useState("");
  const [playingId, setPlayingId] = useState<string>();
  const [previewError, setPreviewError] = useState("");
  const [confirmDeleteId, setConfirmDeleteId] = useState<string>();
  const audioRef = useRef<HTMLAudioElement>(undefined);
  const objectUrlRef = useRef<string>(undefined);
  const deleting = useJob<"delete">();

  // Cloning state
  const [cloneName, setCloneName] = useState("");
  const [cloneLang, setCloneLang] = useState("ko");
  const [sampleBlob, setSampleBlob] = useState<Blob>();
  const [sampleName, setSampleName] = useState("");
  const [sampleUrl, setSampleUrl] = useState("");
  const [dragging, setDragging] = useState(false);
  const [recording, setRecording] = useState(false);
  const [recordSeconds, setRecordSeconds] = useState(0);
  const recorderRef = useRef<MediaRecorder>(undefined);
  const chunksRef = useRef<Blob[]>([]);
  const timerRef = useRef<number>(undefined);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const cloning = useJob<"clone">();

  const stopPreview = () => {
    audioRef.current?.pause();
    audioRef.current = undefined;
    if (objectUrlRef.current) {
      URL.revokeObjectURL(objectUrlRef.current);
      objectUrlRef.current = undefined;
    }
    setPlayingId(undefined);
  };

  useEffect(() => {
    return () => {
      stopPreview();
      if (sampleUrl) URL.revokeObjectURL(sampleUrl);
      if (timerRef.current) window.clearInterval(timerRef.current);
      recorderRef.current?.stream.getTracks().forEach((t) => t.stop());
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const clonedCount = useMemo(() => voices.filter((v) => v.is_cloned).length, [voices]);
  const koreanCount = useMemo(() => voices.filter(isKorean).length, [voices]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return voices.filter((v) => {
      if (filter === "cloned" && !v.is_cloned) return false;
      if (filter === "ko" && !isKorean(v)) return false;
      if (filter === "other" && (v.is_cloned || isKorean(v))) return false;
      if (q && !`${v.name} ${v.id} ${v.language}`.toLowerCase().includes(q)) return false;
      return true;
    });
  }, [voices, filter, query]);

  const playPreview = async (voice: VoiceInfo) => {
    if (playingId === voice.id) {
      stopPreview();
      return;
    }
    stopPreview();
    setPreviewError("");
    setPlayingId(voice.id);
    try {
      let src: string;
      if (voice.has_preview) {
        src = await api.voicePreviewUrl(voice.id);
        objectUrlRef.current = src;
      } else {
        const speech = await api.speakText("안녕하세요, 목소리 미리 듣기입니다.", voice.id);
        if (!speech?.audio_base64) throw new Error("미리 듣기 음성이 비어 있습니다.");
        src = `data:${speech.mime_type};base64,${speech.audio_base64}`;
      }
      const audio = new Audio(src);
      audioRef.current = audio;
      audio.onended = () => {
        if (audioRef.current === audio) stopPreview();
      };
      audio.onerror = () => {
        if (audioRef.current === audio) {
          stopPreview();
          setPreviewError("음성을 재생하지 못했습니다.");
        }
      };
      await playThroughSpeaker(audio);
    } catch (e) {
      stopPreview();
      setPreviewError(e instanceof Error ? e.message : "미리 듣기에 실패했습니다.");
    }
  };

  const setSample = (blob: Blob, name: string) => {
    if (sampleUrl) URL.revokeObjectURL(sampleUrl);
    setSampleBlob(blob);
    setSampleName(name);
    setSampleUrl(URL.createObjectURL(blob));
    cloning.clear();
  };

  const onFilePick = (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (file) setSample(file, file.name);
    e.target.value = "";
  };

  const onDrop = (e: DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    setDragging(false);
    const file = e.dataTransfer.files?.[0];
    if (file) setSample(file, file.name);
  };

  const toggleRecording = async () => {
    if (recording) {
      recorderRef.current?.stop();
      setRecording(false);
      if (timerRef.current) window.clearInterval(timerRef.current);
      timerRef.current = undefined;
      return;
    }
    if (!navigator.mediaDevices?.getUserMedia || typeof MediaRecorder === "undefined") {
      setPreviewError("이 브라우저에서는 마이크 녹음을 지원하지 않습니다.");
      return;
    }
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      const recorder = new MediaRecorder(stream);
      chunksRef.current = [];
      recorder.ondataavailable = (ev) => {
        if (ev.data.size > 0) chunksRef.current.push(ev.data);
      };
      recorder.onstop = () => {
        stream.getTracks().forEach((t) => t.stop());
        const type = recorder.mimeType || "audio/webm";
        const ext = type.includes("ogg") ? "ogg" : type.includes("mp4") ? "m4a" : "webm";
        const blob = new Blob(chunksRef.current, { type });
        setSample(blob, `recording-${Date.now()}.${ext}`);
      };
      recorderRef.current = recorder;
      setRecordSeconds(0);
      setRecording(true);
      recorder.start();
      timerRef.current = window.setInterval(() => setRecordSeconds((s) => s + 1), 1000);
    } catch (e) {
      setPreviewError(e instanceof Error ? e.message : "마이크 권한을 얻지 못했습니다.");
    }
  };

  const submitClone = () => {
    if (!sampleBlob || !cloneName.trim()) return;
    void cloning.run("clone", async () => {
      const audio_base64 = await fileToBase64(sampleBlob);
      const res = await api.cloneVoice({
        name: cloneName.trim(),
        audio_base64,
        filename: sampleName || "sample.wav",
        language: cloneLang,
      });
      await onRefresh();
      if (res?.voice?.id) onSelect(res.voice.id);
      setCloneName("");
      if (sampleUrl) URL.revokeObjectURL(sampleUrl);
      setSampleBlob(undefined);
      setSampleName("");
      setSampleUrl("");
      setFilter("cloned");
    });
  };

  const confirmDelete = (voice: VoiceInfo) => {
    void deleting.run("delete", async () => {
      await api.deleteVoice(voice.id);
      setConfirmDeleteId(undefined);
      if (selectedId === voice.id) onSelect("");
      await onRefresh();
    });
  };

  return (
    <>
      <Card
        title="목소리 선택"
        hint={`${voices.length}개의 보이스 (복제 ${clonedCount} · 한국어 ${koreanCount}) — 클릭하면 바로 적용됩니다.`}
        action={
          <button type="button" disabled={!online} onClick={() => void onRefresh()} className={BUTTON}>
            목록 새로고침
          </button>
        }
        keywords="목소리 보이스 변경 선택 미리 듣기 복제 voice speaker clone"
      >
        <Block>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <Segmented<Filter>
              label="목소리 필터"
              value={filter}
              options={FILTERS}
              disabled={false}
              onChange={setFilter}
            />
            <input
              type="search"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="이름 또는 언어 검색…"
              aria-label="목소리 검색"
              className={`${FIELD} max-w-52`}
            />
          </div>
          {previewError && (
            <p className="mt-2 text-xs text-rose-400">{previewError}</p>
          )}
          {deleting.outcome && (
            <OutcomeText outcome={deleting.outcome} className="mt-2" />
          )}
          {filtered.length === 0 ? (
            <div className="mt-3">
              <Empty>
                {filter === "cloned"
                  ? "아직 복제한 목소리가 없습니다. 아래에서 10~30초 샘플을 올려 추가하세요."
                  : "조건에 맞는 목소리가 없습니다."}
              </Empty>
            </div>
          ) : (
            <div className="mt-3 grid grid-cols-1 gap-2 sm:grid-cols-2">
              {filtered.map((voice) => {
                const active = selectedId === voice.id;
                const isPlaying = playingId === voice.id;
                const confirming = confirmDeleteId === voice.id;
                return (
                  <div
                    key={voice.id}
                    className={`flex items-center justify-between gap-2 rounded-xl border px-3 py-2.5 transition-colors ${
                      active
                        ? "border-shell bg-shell/10"
                        : "border-line bg-surface/60 hover:border-muted/60"
                    }`}
                  >
                    <button
                      type="button"
                      disabled={disabled}
                      onClick={() => onSelect(voice.id)}
                      className="min-w-0 flex-1 text-left disabled:opacity-50"
                    >
                      <div className="flex items-center gap-1.5">
                        <span className="truncate text-sm font-medium text-text">{voice.name}</span>
                        {voice.is_cloned && (
                          <span className="shrink-0 rounded-full bg-shell/20 px-1.5 py-0.5 text-[10px] font-medium text-shell">
                            복제됨
                          </span>
                        )}
                        {active && (
                          <span className="shrink-0 rounded-full bg-emerald-500/20 px-1.5 py-0.5 text-[10px] font-medium text-emerald-400">
                            사용 중
                          </span>
                        )}
                      </div>
                      <div className="mt-0.5 flex items-center gap-2 text-[11px] text-muted">
                        <span>{formatLang(voice.language)}</span>
                        <span className="truncate font-mono opacity-60">{voice.id}</span>
                      </div>
                    </button>
                    <div className="flex shrink-0 items-center gap-1">
                      <button
                        type="button"
                        disabled={!online}
                        title={isPlaying ? "정지" : "미리 듣기"}
                        aria-label={`${voice.name} 미리 듣기`}
                        onClick={() => void playPreview(voice)}
                        className={`rounded-lg border px-2 py-1 text-xs transition-colors ${
                          isPlaying
                            ? "border-shell/60 bg-shell/15 text-shell"
                            : "border-line text-muted hover:bg-line hover:text-text"
                        }`}
                      >
                        <span className="flex items-center gap-1">
                          <VolumeIcon size={13} />
                          {isPlaying ? "정지" : "듣기"}
                        </span>
                      </button>
                      {voice.is_cloned && (
                        confirming ? (
                          <div className="flex items-center gap-1">
                            <button
                              type="button"
                              disabled={deleting.working !== undefined}
                              onClick={() => confirmDelete(voice)}
                              className="rounded-lg border border-rose-500/50 bg-rose-500/15 px-2 py-1 text-xs text-rose-300 hover:bg-rose-500/25"
                            >
                              삭제
                            </button>
                            <button
                              type="button"
                              onClick={() => setConfirmDeleteId(undefined)}
                              className="rounded-lg border border-line px-1.5 py-1 text-xs text-muted hover:text-text"
                            >
                              취소
                            </button>
                          </div>
                        ) : (
                          <button
                            type="button"
                            title="복제 음성 삭제"
                            aria-label={`${voice.name} 삭제`}
                            onClick={() => setConfirmDeleteId(voice.id)}
                            className="rounded-lg border border-line p-1 text-muted hover:border-rose-500/50 hover:text-rose-400"
                          >
                            <TrashIcon size={13} />
                          </button>
                        )
                      )}
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </Block>
      </Card>

      {canClone && (
        <Card
          title="보이스 클로닝 (새 목소리 추가)"
          hint="10~30초의 잡음 없는 깨끗한 샘플 오디오를 올리거나 마이크로 녹음하면 바로 복제되어 목록에 추가됩니다."
          keywords="보이스 클로닝 목소리 복제 학습 샘플 녹음 업로드 zonos3"
        >
          <Block>
            <div className="flex flex-col gap-3">
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-[1fr_auto]">
                <input
                  type="text"
                  value={cloneName}
                  onChange={(e) => setCloneName(e.target.value)}
                  placeholder="새 목소리 이름 (예: 내 목소리, 나레이션)"
                  aria-label="새 목소리 이름"
                  disabled={!online || cloning.working !== undefined}
                  className={FIELD}
                />
                <Segmented<string>
                  label="복제 음성 언어"
                  value={cloneLang}
                  options={CLONE_LANGUAGES}
                  disabled={!online || cloning.working !== undefined}
                  onChange={setCloneLang}
                />
              </div>

              <div
                onDragOver={(e) => {
                  e.preventDefault();
                  setDragging(true);
                }}
                onDragLeave={() => setDragging(false)}
                onDrop={onDrop}
                className={`flex flex-col items-center justify-center gap-2 rounded-xl border border-dashed px-4 py-5 text-center transition-colors ${
                  dragging
                    ? "border-shell bg-shell/10"
                    : "border-line bg-surface/40"
                }`}
              >
                <input
                  ref={fileInputRef}
                  type="file"
                  accept="audio/*,.wav,.mp3,.m4a,.ogg,.flac,.webm"
                  onChange={onFilePick}
                  className="hidden"
                />
                <p className="text-xs text-muted">
                  {sampleName
                    ? `선택된 파일: ${sampleName}`
                    : "오디오 파일(.wav, .mp3, .m4a, .ogg, .flac)을 여기로 끌어다 놓거나 선택하세요."}
                </p>
                <div className="flex flex-wrap items-center justify-center gap-2">
                  <button
                    type="button"
                    disabled={!online || recording || cloning.working !== undefined}
                    onClick={() => fileInputRef.current?.click()}
                    className={BUTTON}
                  >
                    파일 선택
                  </button>
                  <button
                    type="button"
                    disabled={!online || cloning.working !== undefined}
                    onClick={() => void toggleRecording()}
                    className={recording ? "rounded-lg border border-rose-500/60 bg-rose-500/15 px-3 py-1.5 text-xs font-medium text-rose-300" : BUTTON}
                  >
                    <span className="flex items-center gap-1.5">
                      <MicIcon size={13} />
                      {recording ? `녹음 중 ${formatSeconds(recordSeconds)} · 정지` : "마이크로 녹음"}
                    </span>
                  </button>
                </div>
                {sampleUrl && (
                  <audio controls src={sampleUrl} className="mt-2 h-9 w-full max-w-md" />
                )}
              </div>

              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="min-w-0 text-xs">
                  {cloning.outcome ? (
                    <OutcomeText outcome={cloning.outcome} />
                  ) : (
                    <span className="text-muted">복제가 완료되면 자동으로 목록에 추가되고 현재 목소리로 선택됩니다.</span>
                  )}
                </div>
                <button
                  type="button"
                  disabled={
                    !online ||
                    !sampleBlob ||
                    !cloneName.trim() ||
                    recording ||
                    cloning.working !== undefined
                  }
                  onClick={submitClone}
                  className={`${PRIMARY} flex items-center gap-1.5`}
                >
                  <SparklesIcon size={14} />
                  {cloning.working === "clone" ? "복제 중…" : "목소리 복제하기"}
                </button>
              </div>
            </div>
          </Block>
        </Card>
      )}
    </>
  );
}
