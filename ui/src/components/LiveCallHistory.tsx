import { useCallback, useEffect, useState } from "react";
import { api } from "../api";
import { isLiveBackend, LIVE_NAMES, type CallLine } from "../liveAudio";
import type { LiveCallDetail, LiveCallSummary } from "../types";
import { useLiveVoiceContext } from "../useLiveVoice";
import { RefreshIcon, TrashIcon } from "./Icons";
import { Block, BUTTON, Card } from "./SettingsParts";

const TOOL_LABELS: Record<string, string> = {
  kame_ask_node: "서버 요청",
  kame_spawn_worker: "워커 시작",
  kame_worker_status: "워커 상태",
  kame_voice_note: "음성 메모",
  kame_live_file: "라이브 파일",
};

/** What was said and done in a call, in order. */
export function CallLines({ lines }: { lines: CallLine[] }) {
  if (lines.length === 0) return <p className="text-muted">아직 대화가 없습니다.</p>;
  return (
    <ol className="flex flex-col gap-1">
      {lines.map((line, i) =>
        line.kind === "tool" ? (
          <li key={i} className="flex gap-1.5 text-shell">
            <span className="shrink-0">⚡ {TOOL_LABELS[line.tool_name ?? ""] ?? line.tool_name}</span>
            <span className="selectable min-w-0 break-words whitespace-pre-wrap text-muted">
              {line.role === "result" ? `→ ${line.text}` : line.text}
            </span>
          </li>
        ) : (
          <li key={i} className={`flex gap-1.5 ${line.role === "user" ? "text-muted" : "text-text"}`}>
            <span className="w-5 shrink-0">{line.role === "user" ? "나" : "AI"}</span>
            <span className="selectable min-w-0 break-words whitespace-pre-wrap">{line.text}</span>
          </li>
        ),
      )}
    </ol>
  );
}

const when = (at: string) =>
  new Date(at).toLocaleString(undefined, { month: "numeric", day: "numeric", hour: "2-digit", minute: "2-digit" });

/** Past live calls, to read again. */
export function LiveCallHistory() {
  const { status } = useLiveVoiceContext();
  const [calls, setCalls] = useState<LiveCallSummary[] | null>(null);
  const [open, setOpen] = useState<LiveCallDetail | null>(null);
  const [error, setError] = useState("");

  const load = useCallback(() => {
    api
      .liveCalls()
      .then((list) => {
        setCalls(list);
        setError("");
      })
      .catch((e: Error) => setError(e.message));
  }, []);
  // Again once a call is over, which adds to the list.
  useEffect(() => {
    if (status === "idle" || status === "error") load();
  }, [status, load]);

  const toggle = (id: string) => {
    if (open?.call.id === id) return setOpen(null);
    api.liveCall(id).then(setOpen, (e: Error) => setError(e.message));
  };
  const remove = (id: string) => {
    api.deleteLiveCall(id).then(() => {
      if (open?.call.id === id) setOpen(null);
      setCalls((list) => list?.filter((c) => c.id !== id) ?? null);
    }, (e: Error) => setError(e.message));
  };

  return (
    <Card
      title="라이브 통화 내역"
      hint="지난 실시간 통화의 대화와 도구 실행 기록입니다."
      keywords="통화 기록 내역 history gemini live transcript"
      action={
        <button type="button" onClick={load} className={`${BUTTON} flex items-center gap-1 text-xs`}>
          <RefreshIcon size={12} />
          새로고침
        </button>
      }
    >
      <Block>
        {error && <p role="alert" className="mb-2 text-xs text-danger">{error}</p>}
        {calls === null ? (
          <p className="text-xs text-muted">불러오는 중…</p>
        ) : calls.length === 0 ? (
          <p className="text-xs text-muted">아직 통화 내역이 없습니다.</p>
        ) : (
          <ul className="flex max-h-[28rem] flex-col gap-1.5 overflow-y-auto text-xs">
            {calls.map((c) => {
              const expanded = open?.call.id === c.id;
              return (
                <li key={c.id} className="rounded-lg border border-line">
                  <div className="flex items-center gap-2 px-3 py-2">
                    <button
                      type="button"
                      aria-expanded={expanded}
                      onClick={() => toggle(c.id)}
                      className="flex min-w-0 flex-1 items-center gap-2 text-left"
                    >
                      <span className="shrink-0 rounded-full border border-shell/40 px-2 py-0.5 text-[11px] text-shell">
                        {isLiveBackend(c.backend) ? LIVE_NAMES[c.backend] : c.backend}
                      </span>
                      <span className="shrink-0 text-muted">{when(c.started_at)}</span>
                      <span className="min-w-0 flex-1 truncate">{c.preview ?? "(대화 없음)"}</span>
                      <span className="shrink-0 text-muted" title={c.model}>
                        {c.entry_count}개
                      </span>
                    </button>
                    <button
                      type="button"
                      aria-label="통화 내역 삭제"
                      title="삭제"
                      onClick={() => remove(c.id)}
                      className="shrink-0 rounded p-1 text-muted hover:bg-line hover:text-danger"
                    >
                      <TrashIcon size={13} />
                    </button>
                  </div>
                  {expanded && open && (
                    <div className="border-t border-line px-3 py-2">
                      <p className="mb-1.5 text-[11px] text-muted">
                        {open.call.model}
                        {open.call.end_reason && ` · ${open.call.end_reason}`}
                      </p>
                      <CallLines lines={open.entries} />
                    </div>
                  )}
                </li>
              );
            })}
          </ul>
        )}
      </Block>
    </Card>
  );
}
