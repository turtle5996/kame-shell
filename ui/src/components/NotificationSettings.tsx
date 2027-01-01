import { useEffect, useId, useRef } from "react";
import { getPreferences, MIN_VOLUME, setPreferences, usePreferences } from "../preferences";
import { playNotificationSound, SOUNDS } from "../sound";
import { PushSettings } from "./PushSettings";
import { BUTTON, Card, Highlight, Row, Switch } from "./SettingsParts";

export function NotificationSettings({ online, active }: { online: boolean; active: boolean }) {
  const { soundId, soundVolume, soundOnReply, soundOnTask, soundOnlyBackground } = usePreferences();
  const name = useId();
  const slider = useRef<HTMLInputElement>(null);
  const off = soundId === "off";
  const percent = Math.round(soundVolume * 100);

  // React's onChange follows every movement; the native event waits for the release.
  useEffect(() => {
    const input = slider.current;
    const test = () => {
      const now = getPreferences();
      void playNotificationSound(now.soundId, now.soundVolume);
    };
    input?.addEventListener("change", test);
    return () => input?.removeEventListener("change", test);
  }, []);

  return (
    <>
      <Card title="알림음 선택" hint="이 컴퓨터에만 저장됩니다." keywords={SOUNDS.map((s) => s.label).join(" ")}>
        <div role="radiogroup" aria-label="알림음 선택" className="divide-y divide-line">
          {SOUNDS.map(({ id, label, hint }) => (
            <div key={id} className="flex items-center gap-4 pr-4 has-checked:bg-raised">
              <label className="group flex min-h-14 min-w-0 flex-1 cursor-pointer items-center gap-3 px-4 py-2.5 has-focus-visible:outline-2 has-focus-visible:-outline-offset-2 has-focus-visible:outline-shell">
                <input
                  type="radio"
                  name={name}
                  className="sr-only"
                  checked={id === soundId}
                  onChange={() => setPreferences({ soundId: id })}
                />
                <span
                  aria-hidden
                  className="size-4 shrink-0 rounded-full border border-muted group-has-checked:border-5 group-has-checked:border-shell"
                />
                <span className="min-w-0">
                  <span className="block font-medium">
                    <Highlight text={label} />
                  </span>
                  <span className="block text-xs text-muted">{hint}</span>
                </span>
              </label>
              {id !== "off" && (
                <button
                  type="button"
                  aria-label={`${label} 미리 듣기`}
                  onClick={() => void playNotificationSound(id, soundVolume)}
                  className={`${BUTTON} text-xs`}
                >
                  <span aria-hidden>▶</span> 미리 듣기
                </button>
              )}
            </div>
          ))}
        </div>
      </Card>
      <Card title="볼륨">
        <Row title="알림음 볼륨" hint="손을 떼면 선택한 알림음을 들려줍니다.">
          <input
            ref={slider}
            type="range"
            aria-label="알림음 볼륨"
            aria-valuetext={`${percent}%`}
            min={MIN_VOLUME * 100}
            max={100}
            step={1}
            value={percent}
            disabled={off}
            onChange={(e) => setPreferences({ soundVolume: e.target.valueAsNumber / 100 })}
            className="w-48 shrink-0 cursor-pointer accent-shell disabled:cursor-default disabled:opacity-40"
          />
          <span className="w-10 shrink-0 text-right text-xs text-muted tabular-nums">{percent}%</span>
        </Row>
      </Card>
      <Card title="알림 조건" hint={off ? "알림음이 꺼져 있어 재생되지 않습니다." : undefined}>
        <Row title="AI 답변 완료 시 알림음" hint="AI가 답변을 마치면 재생합니다.">
          <Switch
            label="AI 답변 완료 시 알림음"
            checked={soundOnReply}
            disabled={off}
            onChange={(value) => setPreferences({ soundOnReply: value })}
          />
        </Row>
        <Row title="작업 · 워커 완료 시 알림음" hint="작업 보드의 작업이 완료되면 재생합니다.">
          <Switch
            label="작업 · 워커 완료 시 알림음"
            checked={soundOnTask}
            disabled={off}
            onChange={(value) => setPreferences({ soundOnTask: value })}
          />
        </Row>
        <Row title="창이 백그라운드일 때만 재생" hint="이 창을 보고 있을 때는 소리를 내지 않습니다.">
          <Switch
            label="창이 백그라운드일 때만 재생"
            checked={soundOnlyBackground}
            disabled={off}
            onChange={(value) => setPreferences({ soundOnlyBackground: value })}
          />
        </Row>
      </Card>
      <PushSettings online={online} active={active} />
    </>
  );
}
