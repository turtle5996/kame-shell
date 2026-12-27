import { useCallback, useEffect, useState } from "react";
import { DEFAULT_MIC_SHORTCUT } from "../overlayProtocol";
import { MAX_AUDIO_GAIN, setPreferences, usePreferences } from "../preferences";
import { BUTTON, Card, FIELD, OutcomeText, Row, Switch, useJob } from "./SettingsParts";
import { ShortcutRow } from "./ShortcutRow";

const canChooseSpeaker =
  typeof HTMLMediaElement !== "undefined" && "setSinkId" in HTMLMediaElement.prototype;

const listDevices = async () => (await navigator.mediaDevices?.enumerateDevices()) ?? [];

/** The names are hidden until the microphone may be used, so this asks for it when they are missing. */
async function listNamedDevices(): Promise<MediaDeviceInfo[]> {
  if (!navigator.mediaDevices) throw new Error("이 환경에서는 오디오 장치를 확인할 수 없습니다.");
  const found = await listDevices();
  if (found.some((d) => d.kind === "audioinput" && d.label)) return found;
  const stream = await navigator.mediaDevices.getUserMedia({ audio: true }).catch((e: DOMException) => {
    throw new Error(
      e.name === "NotFoundError"
        ? "연결된 마이크가 없습니다."
        : "장치 이름을 보려면 시스템 설정에서 마이크 권한을 허용하세요.",
    );
  });
  try {
    return await listDevices();
  } finally {
    stream.getTracks().forEach((track) => track.stop());
  }
}

interface DeviceSelectProps {
  label: string;
  kind: MediaDeviceKind;
  devices: MediaDeviceInfo[];
  value: string;
  disabled?: boolean;
  onChange: (id: string) => void;
}

function DeviceSelect({ label, kind, devices, value, disabled, onChange }: DeviceSelectProps) {
  // Chromium also lists the system's choice as a device of its own.
  const choices = devices.filter(
    (d) => d.kind === kind && d.deviceId && d.deviceId !== "default" && d.deviceId !== "communications",
  );
  return (
    <select
      aria-label={label}
      value={value}
      disabled={disabled}
      onChange={(e) => onChange(e.target.value)}
      className={`${FIELD} max-w-60`}
    >
      <option value="">시스템 기본</option>
      {value && !choices.some((d) => d.deviceId === value) && (
        <option value={value}>선택한 장치 (연결 안 됨)</option>
      )}
      {choices.map((d, i) => (
        <option key={d.deviceId} value={d.deviceId}>
          {d.label || `장치 ${i + 1}`}
        </option>
      ))}
    </select>
  );
}

interface Props {
  active: boolean;
  /** The browser's own speech recognition and voices always use the system's devices. */
  browserStt: boolean;
  browserTts: boolean;
}

const setMicShortcut = (micShortcut: string) => setPreferences({ micShortcut });

/** Which microphone and speaker this window uses; stored here, as other machines have other ones. */
export function AudioDevices({ active, browserStt, browserTts }: Props) {
  const { micDeviceId, speakerDeviceId, micVolume, liveVoiceVolume, micEchoCancellation, micShortcut, overlayShortcut } = usePreferences();
  const [devices, setDevices] = useState<MediaDeviceInfo[]>([]);
  const job = useJob<"refresh">();
  const micPercent = Math.round(micVolume * 100);
  const livePercent = Math.round(liveVoiceVolume * 100);

  const refresh = useCallback(() => {
    listDevices().then(setDevices, () => {});
  }, []);
  useEffect(() => {
    if (!active) return;
    refresh();
    navigator.mediaDevices?.addEventListener("devicechange", refresh);
    return () => navigator.mediaDevices?.removeEventListener("devicechange", refresh);
  }, [active, refresh]);

  return (
    <Card
      title="오디오 장치 (마이크 · 스피커)"
      hint="이 창에만 적용됩니다."
      keywords="마이크 스피커 입력 출력 장치 이어폰 airpods usb 에코 제거 통화 모드 덕킹 소리 단축키 음소거"
      action={
        <button
          type="button"
          disabled={job.working !== undefined}
          onClick={() => void job.run("refresh", async () => setDevices(await listNamedDevices()))}
          className={BUTTON}
        >
          {job.working ? "확인 중…" : "장치 새로고침"}
        </button>
      }
    >
      <Row
        title="마이크 선택"
        hint={
          job.outcome ? (
            <OutcomeText outcome={job.outcome} />
          ) : browserStt ? (
            "브라우저 내장 인식은 시스템 기본 마이크를 사용합니다. 다른 인식 방식에 적용됩니다."
          ) : (
            "말할 때 사용할 마이크입니다."
          )
        }
      >
        <DeviceSelect
          label="마이크 선택"
          kind="audioinput"
          devices={devices}
          value={micDeviceId}
          onChange={(id) => setPreferences({ micDeviceId: id })}
        />
      </Row>
      <Row
        title="스피커 선택"
        hint={
          !canChooseSpeaker
            ? "macOS WebView는 시스템 출력 장치를 따릅니다. Chrome/웹에서는 직접 선택할 수 있습니다."
            : browserTts
              ? "브라우저 내장 음성은 시스템 기본 스피커로 나옵니다. 다른 출력 방식에 적용됩니다."
              : "AI 답변을 들을 스피커입니다."
        }
      >
        <DeviceSelect
          label="스피커 선택"
          kind="audiooutput"
          devices={devices}
          value={speakerDeviceId}
          disabled={!canChooseSpeaker}
          onChange={(id) => setPreferences({ speakerDeviceId: id })}
        />
      </Row>
      <Row title="마이크 볼륨" hint="실시간 통화에서 마이크 입력 크기를 조절합니다 (기본 100%).">
        <div className="flex shrink-0 items-center gap-2">
          <input
            type="range"
            aria-label="마이크 볼륨"
            aria-valuetext={`${micPercent}%`}
            min={0}
            max={MAX_AUDIO_GAIN * 100}
            step={5}
            value={micPercent}
            onChange={(e) => setPreferences({ micVolume: e.target.valueAsNumber / 100 })}
            className="w-40 shrink-0 cursor-pointer accent-shell"
          />
          <span className="w-11 shrink-0 text-right text-xs text-muted tabular-nums">{micPercent}%</span>
          {micPercent !== 100 && (
            <button
              type="button"
              onClick={() => setPreferences({ micVolume: 1 })}
              className="rounded px-1.5 py-0.5 text-[11px] text-muted hover:bg-line hover:text-text"
            >
              초기화
            </button>
          )}
        </div>
      </Row>
      <Row title="실시간 음성 볼륨" hint="Gemini Live / OpenAI Realtime AI 목소리 크기를 조절합니다 (기본 100%).">
        <div className="flex shrink-0 items-center gap-2">
          <input
            type="range"
            aria-label="실시간 음성 볼륨"
            aria-valuetext={`${livePercent}%`}
            min={0}
            max={MAX_AUDIO_GAIN * 100}
            step={5}
            value={livePercent}
            onChange={(e) => setPreferences({ liveVoiceVolume: e.target.valueAsNumber / 100 })}
            className="w-40 shrink-0 cursor-pointer accent-shell"
          />
          <span className="w-11 shrink-0 text-right text-xs text-muted tabular-nums">{livePercent}%</span>
          {livePercent !== 100 && (
            <button
              type="button"
              onClick={() => setPreferences({ liveVoiceVolume: 1 })}
              className="rounded px-1.5 py-0.5 text-[11px] text-muted hover:bg-line hover:text-text"
            >
              초기화
            </button>
          )}
        </div>
      </Row>
      <Row
        title="에코 제거 (통화 모드)"
        hint="끄면 OS가 스피커·다른 앱 소리를 줄이거나 음질을 떨어뜨리지 않고, 실시간 통화에서는 앱이 AI 목소리의 에코만 제거합니다. 다음 통화부터 적용됩니다."
      >
        <Switch
          label="에코 제거 (통화 모드)"
          checked={micEchoCancellation}
          onChange={(checked) => setPreferences({ micEchoCancellation: checked })}
        />
      </Row>
      <ShortcutRow
        title="마이크 켜기 / 끄기 단축키"
        hint="라이브 통화 중에는 다른 앱을 쓰고 있어도 작동합니다. 누른 뒤 원하는 키 조합을 입력하세요. Esc로 취소합니다."
        value={micShortcut}
        fallback={DEFAULT_MIC_SHORTCUT}
        taken={overlayShortcut}
        command="mic_set_shortcut"
        enabled
        onChange={setMicShortcut}
      />
    </Card>
  );
}
