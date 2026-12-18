import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../api";
import type { SharedMemory } from "../types";
import { BUTTON, Card, formatTime, LoadError, OutcomeText, Row, useJob } from "./SettingsParts";

const count = new Intl.NumberFormat("ko");
const SAVE_KEYS = /Mac/.test(navigator.userAgent) ? "⌘S" : "Ctrl+S";
const PLACEHOLDER = `예:
- 항상 한국어로 답하기
- 커밋하기 전에 테스트 실행하기`;

/** Unsaved text. Outlives the settings, which Escape closes. */
let kept: string | undefined;

interface Props {
  online: boolean;
  /** The section is showing. */
  active: boolean;
}

export function SharedMemorySettings({ online, active }: Props) {
  const [stored, setStored] = useState<SharedMemory>();
  const [loadError, setLoadError] = useState<string>();
  const [draft, setDraft] = useState(kept);
  const { working, outcome, run, clear } = useJob<"save">();
  /** Counts requests; an answer that was overtaken is dropped. */
  const turn = useRef(0);

  const edit = (text: string | undefined) => {
    kept = text;
    setDraft(text);
  };

  const load = useCallback(() => {
    const mine = ++turn.current;
    api.sharedMemory().then(
      (memory) => {
        if (turn.current !== mine) return;
        setStored(memory);
        setLoadError(undefined);
      },
      (e: Error) => {
        if (turn.current === mine) setLoadError(e.message);
      },
    );
  }, []);

  // Again on every visit: it may have been changed on another server.
  useEffect(() => {
    if (active && online) load();
  }, [active, online, load]);

  const text = draft ?? stored?.content ?? "";
  const dirty = stored !== undefined && text !== stored.content;
  const bytes = new TextEncoder().encode(text).length;
  const tooLong = stored !== undefined && bytes > stored.max_bytes;
  const canSave = dirty && !tooLong && online && !working;

  const save = () =>
    run("save", async () => {
      turn.current++;
      const answer = await api.saveSharedMemory(text);
      setStored(answer);
      // Whatever was typed while saving is still to be saved.
      if (kept === text) edit(undefined);
      const missing = answer.servers.filter((s) => s.error).length;
      return {
        ok: true,
        message: missing ? `저장했습니다. 서버 ${missing}대에는 아직 반영되지 않았습니다.` : "모든 서버에 저장했습니다.",
      };
    });

  useEffect(() => {
    if (!active) return;
    const onKey = (e: KeyboardEvent) => {
      // By its place on the keyboard too: Korean input turns the letter into ㄴ.
      const isS = e.code === "KeyS" || e.key.toLowerCase() === "s";
      if (!isS || !(e.metaKey || e.ctrlKey) || e.altKey || e.shiftKey) return;
      e.preventDefault();
      if (!e.repeat && canSave) void save();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  if (!stored) {
    // Never an empty form: saving one would erase what is on the servers.
    if (loadError) {
      return (
        <div className="rounded-xl border border-line bg-ink">
          <LoadError what="공통 메모리를" error={loadError} onRetry={load} />
        </div>
      );
    }
    return online ? (
      <div role="status" aria-label="불러오는 중" className="h-80 animate-pulse rounded-xl border border-line bg-ink" />
    ) : (
      <p className="text-muted">Main Host에 연결되면 공통 메모리가 여기에 표시됩니다.</p>
    );
  }

  return (
    <form
      aria-label="공통 메모리"
      className="space-y-7"
      onSubmit={(e) => {
        e.preventDefault();
        if (canSave) void save();
      }}
    >
      <Card
        title="공통 메모리"
        keywords="전체 공유 모든 AI 모든 서버 장기 기억"
        hint="다음 메시지부터 적용됩니다. 매번 함께 전송되므로 짧을수록 토큰을 아낍니다. 비밀번호나 API 키는 적지 마세요."
        action={
          <span className={`shrink-0 text-xs tabular-nums ${tooLong ? "text-danger" : "text-muted"}`}>
            {count.format(bytes)} / {count.format(stored.max_bytes)}바이트
          </span>
        }
      >
        <textarea
          aria-label="공통 메모리 내용"
          aria-invalid={tooLong}
          rows={16}
          value={text}
          onChange={(e) => {
            clear();
            edit(e.target.value === stored.content ? undefined : e.target.value);
          }}
          placeholder={PLACEHOLDER}
          spellCheck={false}
          className="block w-full resize-y rounded-xl bg-transparent px-4 py-3 font-mono text-xs leading-5 placeholder:font-sans placeholder:text-muted"
        />
      </Card>
      {stored.servers.length > 0 && (
        <Card
          title="서버별 반영 상태"
          hint={stored.updated_at ? `마지막 저장: ${formatTime(stored.updated_at)}` : undefined}
          action={
            <button type="button" onClick={load} disabled={!online || !!working} className={BUTTON}>
              다시 확인
            </button>
          }
        >
          {stored.servers.map(({ name, error }, index) => (
            <Row key={index} title={name} hint={error && `${error} 다시 연결되면 자동으로 반영됩니다.`}>
              <span className={`shrink-0 text-xs ${error ? "text-muted" : "text-shell"}`}>
                {error ? "대기 중" : "✓ 반영됨"}
              </span>
            </Row>
          ))}
        </Card>
      )}
      <div className="sticky bottom-0 z-10 flex items-center gap-2 border-t border-line bg-panel py-3">
        <div className="min-w-0 flex-1">
          {outcome ? (
            <OutcomeText outcome={outcome} />
          ) : (
            <p role="status" className={`text-xs ${dirty ? "text-emerald-300" : "text-muted"}`}>
              {tooLong
                ? "너무 깁니다. 내용을 줄여 주세요."
                : dirty
                  ? "● 변경 사항 있음"
                  : loadError && `최신 내용을 불러오지 못했습니다: ${loadError}`}
            </p>
          )}
        </div>
        {dirty && (
          <button
            type="button"
            disabled={!!working}
            onClick={() => {
              clear();
              edit(undefined);
            }}
            className={BUTTON}
          >
            되돌리기
          </button>
        )}
        <button
          type="submit"
          title={`저장 (${SAVE_KEYS})`}
          disabled={!canSave}
          className="shrink-0 rounded-md border border-line px-3.5 py-1 font-semibold text-muted enabled:border-emerald-500 enabled:bg-emerald-600 enabled:text-white enabled:hover:bg-emerald-500"
        >
          {working ? "저장 중…" : "저장"}
        </button>
      </div>
    </form>
  );
}
