import { useCallback, useEffect, useState, type FormEvent } from "react";
import { api, onEvent } from "../api";
import type { FailoverConfig, FailoverStatus } from "../types";
import {
  BUTTON,
  Card,
  Empty,
  Labeled,
  LoadError,
  MONO_FIELD,
  OutcomeText,
  PRIMARY,
  Row,
  Switch,
  formatTime,
  useJob,
} from "./SettingsParts";

const STATES: Record<FailoverStatus["state"], [label: string, dot: string]> = {
  hub: ["Main Host로 작동 중", "bg-shell"],
  connected: ["상위 Main Host에 연결됨", "bg-shell"],
  standalone: ["단독 작동 중", "bg-danger"],
  resyncing: ["재동기화 중", "bg-muted"],
};

/** What the connected server does when the Main Host above it goes away. */
export function FailoverSettings({ online, active }: { online: boolean; active: boolean }) {
  const [status, setStatus] = useState<FailoverStatus>();
  const [error, setError] = useState("");
  // Undefined until edited, so fields follow what the server has stored.
  const [url, setUrl] = useState<string>();
  const [timeout, setTimeoutSecs] = useState<string>();
  const [token, setToken] = useState("");
  const { working, outcome, run, clear } = useJob<"save" | "auto" | "resync">();

  const load = useCallback(
    () =>
      api.failoverStatus().then(
        (next) => {
          setStatus(next);
          setError("");
        },
        (e: Error) => setError(e.message),
      ),
    [],
  );
  useEffect(() => {
    if (!active || !online) return;
    void load();
    return onEvent((event) => {
      // A server changes its mode when its Main Host goes away or comes back.
      if (event.type === "node.status" || event.type === "main_host.changed") void load();
    });
  }, [active, online, load]);

  const secs = timeout === undefined ? status?.heartbeat_timeout_secs : Number(timeout);
  const validSecs = secs !== undefined && Number.isInteger(secs) && secs >= 1;
  const changes: FailoverConfig = {
    ...(url !== undefined &&
      url.trim() !== (status?.main_host_url ?? "") && { main_host_url: url.trim() || null }),
    ...(token.trim() && { main_host_token: token.trim() }),
    ...(secs !== status?.heartbeat_timeout_secs && { heartbeat_timeout_secs: secs }),
  };
  const dirty = Object.keys(changes).length > 0;
  const busy = !online || working !== undefined;

  const save = () =>
    run("save", async () => {
      await api.saveFailover(changes);
      await load();
      setUrl(undefined);
      setTimeoutSecs(undefined);
      setToken("");
      return { ok: true, message: "저장했습니다." };
    });
  const setAuto = (auto_standalone: boolean) =>
    run("auto", async () => {
      await api.saveFailover({ auto_standalone });
      await load();
    });
  const resync = () =>
    run("resync", async () => {
      const { accepted } = await api.resyncNow();
      await load();
      return { ok: true, message: `${accepted}개를 Main Host에 동기화했습니다.` };
    });

  return (
    <Card
      title="단독 페일오버"
      keywords="standalone failover 재동기화 타임아웃 main host"
      hint="연결된 서버가 다른 Main Host에 속해 있을 때, 연결이 끊겨도 혼자 계속 작동하게 합니다."
    >
      {error && <LoadError what="페일오버 상태를" error={error} onRetry={() => void load()} />}
      {!status ? (
        !error && <Empty>{online ? "불러오는 중…" : "서버에 연결되면 표시됩니다."}</Empty>
      ) : (
        <>
          <Row
            title={
              <span className="flex items-center gap-2">
                <span className={`size-2 shrink-0 rounded-full ${STATES[status.state]?.[1] ?? "bg-muted"}`} />
                {STATES[status.state]?.[0] ?? status.state}
              </span>
            }
            hint={
              <span className="tabular-nums">
                동기화 안 된 메시지 {status.unsynced_messages}개
                {status.main_host_url && ` · 마지막 연결 ${formatTime(status.last_contact_at)}`}
              </span>
            }
          >
            <button
              type="button"
              disabled={busy || !status.main_host_url || status.state === "resyncing"}
              title={status.main_host_url ? undefined : "상위 Main Host가 설정되지 않았습니다"}
              onClick={() => void resync()}
              className={BUTTON}
            >
              {working === "resync" || status.state === "resyncing" ? "재동기화 중…" : "지금 재동기화"}
            </button>
          </Row>
          <Row title="자동 단독 전환" hint="상위 Main Host의 응답이 끊기면 로컬 AI로 바로 전환합니다.">
            <Switch
              label="자동 단독 전환"
              checked={status.auto_standalone}
              disabled={busy}
              onChange={(value) => void setAuto(value)}
            />
          </Row>
          <form
            className="px-4 py-3"
            onSubmit={(e: FormEvent) => {
              e.preventDefault();
              if (dirty && validSecs && !busy) void save();
            }}
          >
            <div className="grid grid-cols-[3fr_2fr_1fr] gap-3">
              <Labeled label="상위 Main Host 주소">
                {(id) => (
                  <input
                    id={id}
                    value={url ?? status.main_host_url ?? ""}
                    onChange={(e) => {
                      setUrl(e.target.value);
                      clear();
                    }}
                    placeholder="없음 · http://mac-studio:7878"
                    spellCheck={false}
                    autoCapitalize="off"
                    autoCorrect="off"
                    className={MONO_FIELD}
                  />
                )}
              </Labeled>
              <Labeled label="Main Host API 토큰">
                {(id) => (
                  <input
                    id={id}
                    type="password"
                    autoComplete="off"
                    value={token}
                    onChange={(e) => {
                      setToken(e.target.value);
                      clear();
                    }}
                    placeholder="바꿀 때만 입력"
                    className={MONO_FIELD}
                  />
                )}
              </Labeled>
              <Labeled label="타임아웃 (초)">
                {(id) => (
                  <input
                    id={id}
                    type="number"
                    min={1}
                    step={1}
                    value={timeout ?? status.heartbeat_timeout_secs}
                    onChange={(e) => {
                      setTimeoutSecs(e.target.value);
                      clear();
                    }}
                    aria-invalid={!validSecs}
                    className={MONO_FIELD}
                  />
                )}
              </Labeled>
            </div>
            <div className="mt-3 flex items-center gap-3">
              <OutcomeText
                outcome={validSecs ? outcome : { ok: false, message: "타임아웃은 1초 이상의 정수여야 합니다." }}
                className="min-w-0 flex-1"
              />
              <button type="submit" disabled={!dirty || !validSecs || busy} className={PRIMARY}>
                {working === "save" ? "저장 중…" : "저장"}
              </button>
            </div>
          </form>
        </>
      )}
    </Card>
  );
}
