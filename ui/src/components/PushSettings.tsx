import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { api } from "../api";
import type { PushStatus } from "../types";
import { openExternal } from "./Markdown";
import {
  BUTTON,
  Card,
  count,
  Empty,
  GREEN,
  Labeled,
  LoadError,
  MONO_FIELD,
  OutcomeText,
  PILL,
  PRIMARY,
  Row,
  useJob,
  type Outcome,
} from "./SettingsParts";

const TITLE = "Firebase 푸시 알림";
const KEYWORDS = "firebase fcm push 푸시 알림 모바일 휴대폰 서비스 계정 json 테스트";

export function PushSettings({ online, active }: { online: boolean; active: boolean }) {
  const [status, setStatus] = useState<PushStatus>();
  const [error, setError] = useState("");
  const [json, setJson] = useState("");
  const file = useRef<HTMLInputElement>(null);
  const { working, outcome, run, clear } = useJob<"save" | "delete" | "test">();
  const busy = !online || working !== undefined;

  const load = useCallback(
    () =>
      api.pushStatus().then(
        (found) => {
          setStatus(found);
          setError("");
        },
        (e: Error) => setError(e.message),
      ),
    [],
  );
  useEffect(() => {
    if (active && online) void load();
  }, [active, online, load]);

  if (!status) {
    return (
      <Card title={TITLE} keywords={KEYWORDS}>
        {error ? (
          <LoadError what="푸시 알림 설정을" error={error} onRetry={() => void load()} />
        ) : (
          <Empty>{online ? "불러오는 중…" : "서버에 연결되면 표시됩니다."}</Empty>
        )}
      </Card>
    );
  }

  const save = async (): Promise<Outcome> => {
    await api.savePushConfig(json.trim());
    setJson("");
    await load();
    return { ok: true, message: "저장했습니다. 다른 서버에도 자동으로 동기화됩니다." };
  };
  const remove = async (): Promise<Outcome> => {
    await api.deletePushConfig();
    await load();
    return { ok: true, message: "서비스 계정을 삭제했습니다." };
  };
  const test = async (): Promise<Outcome> => {
    const { sent, failed, errors } = await api.testPush();
    // Devices that are gone were removed.
    await load();
    if (failed > 0 || errors.length > 0) {
      return { ok: false, message: `${count.format(sent)}대 전송, ${count.format(failed)}대 실패: ${errors.join(" · ")}` };
    }
    return sent > 0
      ? { ok: true, message: `기기 ${count.format(sent)}대에 보냈습니다.` }
      : { ok: false, message: "등록된 기기가 없습니다. 모바일 앱에서 알림을 허용하세요." };
  };

  return (
    <Card
      title={TITLE}
      keywords={KEYWORDS}
      hint="승인 요청, 답변·작업 완료, 서버 연결 끊김 등을 휴대폰으로 알립니다. 모든 서버가 함께 씁니다."
      action={
        status.configured && (
          <div className="flex gap-2">
            <button type="button" disabled={busy} onClick={() => void run("delete", remove)} className={BUTTON}>
              {working === "delete" ? "삭제 중…" : "삭제"}
            </button>
            <button type="button" disabled={busy} onClick={() => void run("test", test)} className={BUTTON}>
              {working === "test" ? "보내는 중…" : "테스트 알림 보내기"}
            </button>
          </div>
        )
      }
    >
      <Row
        title="상태"
        hint={`${status.project_id ? `프로젝트 ${status.project_id} · ` : ""}등록된 기기 ${count.format(status.device_count)}대`}
      >
        <span className={`${PILL} ${status.configured ? GREEN : "border-line text-muted"}`}>
          {status.configured ? "설정됨" : "설정되지 않음"}
        </span>
      </Row>
      <form
        className="space-y-3 px-4 py-3"
        onSubmit={(e: FormEvent) => {
          e.preventDefault();
          if (json.trim() && !busy) void run("save", save);
        }}
      >
        <p className="text-xs text-muted">
          <button
            type="button"
            className="text-shell hover:underline"
            onClick={() => openExternal("https://console.firebase.google.com/")}
          >
            Firebase 콘솔
          </button>
          의 프로젝트 설정 → 서비스 계정에서 새 비공개 키를 만들고, 받은 JSON 파일을 고르거나 내용을 붙여 넣으세요.
        </p>
        <Labeled label="서비스 계정 JSON">
          {(field) => (
            <textarea
              id={field}
              rows={5}
              value={json}
              onChange={(e) => {
                setJson(e.target.value);
                clear();
              }}
              placeholder={status.configured ? "저장됨 · 바꿀 때만 입력" : '{ "type": "service_account", … }'}
              spellCheck={false}
              autoComplete="off"
              className={`${MONO_FIELD} resize-y`}
            />
          )}
        </Labeled>
        <input
          ref={file}
          type="file"
          accept=".json,application/json"
          aria-label="서비스 계정 JSON 파일"
          className="hidden"
          onChange={(e) => {
            const picked = e.target.files?.[0];
            // So that the same file can be picked again.
            e.target.value = "";
            if (!picked) return;
            clear();
            picked.text().then(setJson, () => {});
          }}
        />
        <div className="flex items-center gap-2">
          <OutcomeText outcome={outcome} className="min-w-0 flex-1" />
          <button type="button" disabled={busy} onClick={() => file.current?.click()} className={BUTTON}>
            파일 선택
          </button>
          <button type="submit" disabled={!json.trim() || busy} className={PRIMARY}>
            {working === "save" ? "저장 중…" : "저장"}
          </button>
        </div>
      </form>
    </Card>
  );
}
