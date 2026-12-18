import { useEffect, useMemo, useState, type FormEvent } from "react";
import { api } from "../api";
import { diffRuns, type DiffKind } from "../diff";
import type { CheckpointInfo } from "../types";
import { formatTime, OutcomeText, useJob } from "./SettingsParts";

/** How long the note about a finished restore stays. */
const NOTE_MS = 6000;

export const newestFirst = (checkpoints: readonly CheckpointInfo[]): CheckpointInfo[] =>
  [...checkpoints].sort((a, b) => Date.parse(b.created_at) - Date.parse(a.created_at));

const clock = new Intl.DateTimeFormat("ko", { hour: "2-digit", minute: "2-digit", hourCycle: "h23" });

/** Local time: only the clock for today, with the date for earlier days. */
export function checkpointTime(iso: string, now = new Date()): string {
  const time = new Date(iso);
  return time.toDateString() === now.toDateString() ? clock.format(time) : formatTime(iso);
}

interface Props {
  projectId: string;
  /** The main checkout when omitted. */
  worktreeId?: string | null;
  /** Read again whenever this grows. */
  revision: number;
  /** The files of the project are different now. */
  onRestored: () => void;
}

/** Saved states of a git project: save one, compare with it, or go back to it. */
export function CheckpointPanel({ projectId, worktreeId, revision, onRestored }: Props) {
  const [checkpoints, setCheckpoints] = useState<CheckpointInfo[]>();
  const [loadError, setLoadError] = useState("");
  const [saves, setSaves] = useState(0);
  const [label, setLabel] = useState("");
  /** The checkpoint whose diff is open. */
  const [compared, setCompared] = useState<string>();
  /** The checkpoint whose restore waits for a confirmation. */
  const [confirming, setConfirming] = useState<string>();
  const { working, outcome, run, clear } = useJob<"save" | "restore">();

  useEffect(() => {
    let stale = false;
    api.listCheckpoints(projectId, worktreeId).then(
      (list) => {
        if (stale) return;
        setCheckpoints(newestFirst(list));
        setLoadError("");
      },
      (e: Error) => stale || setLoadError(e.message),
    );
    return () => {
      stale = true;
    };
  }, [projectId, worktreeId, revision, saves]);

  useEffect(() => {
    if (!outcome?.ok) return;
    const timer = setTimeout(clear, NOTE_MS);
    return () => clearTimeout(timer);
  }, [outcome]);

  const save = (e: FormEvent) => {
    e.preventDefault();
    if (working) return;
    void run("save", async () => {
      await api.createCheckpoint(projectId, label.trim() || undefined, worktreeId);
      setLabel("");
      setSaves((n) => n + 1);
    });
  };

  const restore = (id: string) =>
    run("restore", async () => {
      setConfirming(undefined);
      const result = await api.restoreCheckpoint(projectId, id, worktreeId);
      if (!result.restored) return { ok: false, message: "체크포인트로 되돌리지 못했습니다." };
      onRestored();
      return {
        ok: true,
        message: result.backup_checkpoint_id ? "복원 완료 (복원 전 자동 백업 저장됨)" : "복원 완료",
      };
    });

  const action =
    "shrink-0 rounded-md border border-line px-2 text-xs leading-5.5 text-muted hover:bg-raised hover:text-text disabled:opacity-40 aria-expanded:text-shell";

  return (
    <section className="flex min-h-0 flex-1 flex-col" aria-label="체크포인트">
      <form onSubmit={save} className="flex gap-1.5 border-b border-line px-3 py-2">
        <input
          value={label}
          onChange={(e) => setLabel(e.target.value)}
          maxLength={100}
          aria-label="체크포인트 이름 (선택)"
          placeholder="작업 전 백업..."
          className="min-w-0 flex-1 rounded-md border border-line bg-ink px-2 py-1 placeholder:text-muted"
        />
        <button
          type="submit"
          disabled={working !== undefined}
          className="shrink-0 rounded-md bg-shell px-3 py-1 font-medium text-ink hover:brightness-110 disabled:opacity-40"
        >
          {working === "save" ? "저장 중…" : "저장"}
        </button>
      </form>
      <OutcomeText
        outcome={outcome}
        className={`border-b border-line px-3 py-2 empty:hidden ${outcome?.ok ? "bg-shell/10" : "bg-danger/10"}`}
      />
      <div className="min-h-0 flex-1 overflow-y-auto">
        {loadError && (
          <div role="alert" className="px-3 py-2 text-xs text-danger">
            <p className="selectable break-words">체크포인트를 불러오지 못했습니다: {loadError}</p>
            <button type="button" className={`mt-1.5 ${action}`} onClick={() => setSaves((n) => n + 1)}>
              다시 시도
            </button>
          </div>
        )}
        {!checkpoints && !loadError && <p className="px-3 py-3 text-muted">불러오는 중…</p>}
        {checkpoints?.length === 0 && !loadError && (
          <p className="px-3 py-8 text-center text-muted">저장된 체크포인트가 없습니다</p>
        )}
        <ul className="divide-y divide-line">
          {checkpoints?.map((cp) => {
            const name = cp.label || "이름 없음";
            return (
              <li key={cp.id} className="px-3 py-2">
                <div className="flex items-center gap-2">
                  <span className="min-w-0 flex-1 truncate font-medium" title={name}>
                    {name}
                  </span>
                  <span className="shrink-0 rounded-full bg-line px-2 text-[11px] leading-4.5 text-muted">
                    {cp.changed_files}개 파일
                  </span>
                </div>
                <div className="mt-1 flex flex-wrap items-center gap-1.5">
                  <span className="min-w-0 flex-1 truncate text-xs whitespace-nowrap text-muted tabular-nums">
                    <time dateTime={cp.created_at} title={new Date(cp.created_at).toLocaleString("ko")}>
                      {checkpointTime(cp.created_at)}
                    </time>
                    {" · "}
                    <code className="selectable font-mono">{cp.head_sha.slice(0, 7)}</code>
                  </span>
                  {confirming === cp.id ? (
                    <div
                      role="group"
                      aria-label={`${name}(으)로 되돌리기`}
                      className="flex gap-1.5"
                      onKeyDown={(e) => {
                        if (e.key !== "Escape") return;
                        // This Escape must not leave the workspace as well.
                        e.preventDefault();
                        setConfirming(undefined);
                      }}
                    >
                      <button
                        type="button"
                        disabled={working !== undefined}
                        onClick={() => void restore(cp.id)}
                        className="shrink-0 rounded-md border border-danger/50 px-2 text-xs leading-5.5 text-danger hover:bg-danger/15 disabled:opacity-40"
                      >
                        확인
                      </button>
                      <button type="button" autoFocus className={action} onClick={() => setConfirming(undefined)}>
                        취소
                      </button>
                    </div>
                  ) : (
                    <>
                      <button
                        type="button"
                        aria-label={`${name} Diff`}
                        aria-expanded={compared === cp.id}
                        className={action}
                        onClick={() => setCompared(compared === cp.id ? undefined : cp.id)}
                      >
                        Diff
                      </button>
                      <button
                        type="button"
                        aria-label={`${name}(으)로 되돌리기`}
                        disabled={working !== undefined}
                        className={action}
                        onClick={() => setConfirming(cp.id)}
                      >
                        되돌리기
                      </button>
                    </>
                  )}
                </div>
                {compared === cp.id && (
                  <CheckpointDiff projectId={projectId} worktreeId={worktreeId} id={cp.id} revision={revision} />
                )}
              </li>
            );
          })}
        </ul>
      </div>
    </section>
  );
}

const DIFF_STYLES: Record<DiffKind, string> = {
  meta: "text-muted",
  hunk: "bg-cyan-400/10 text-cyan-300/80",
  add: "bg-shell/15 text-shell",
  remove: "bg-danger/15 text-danger",
  context: "",
};

interface DiffProps {
  projectId: string;
  worktreeId?: string | null;
  id: string;
  revision: number;
}

function CheckpointDiff({ projectId, worktreeId, id, revision }: DiffProps) {
  const [text, setText] = useState<string>();
  const [error, setError] = useState("");
  const runs = useMemo(() => diffRuns(text ?? ""), [text]);

  useEffect(() => {
    let stale = false;
    api.checkpointDiff(projectId, id, worktreeId).then(
      ({ diff }) => {
        if (stale) return;
        setText(diff);
        setError("");
      },
      (e: Error) => stale || setError(e.message),
    );
    return () => {
      stale = true;
    };
  }, [projectId, worktreeId, id, revision]);

  if (error) return <p role="alert" className="selectable mt-2 text-xs break-words text-danger">{error}</p>;
  if (text === undefined) return <p className="mt-2 text-xs text-muted">불러오는 중…</p>;
  if (text.trim() === "") return <p className="mt-2 text-xs text-muted">변경 사항이 없습니다.</p>;
  return (
    <div className="selectable mt-2 max-h-96 overflow-auto rounded-md border border-line bg-ink py-1 font-mono text-xs leading-4.5">
      {/* As wide as its longest line, so the tints reach the end when scrolled. */}
      <div className="w-max min-w-full">
        {runs.map((run, i) => (
          <pre key={i} className={`px-2 ${DIFF_STYLES[run.kind]}`}>
            {run.lines.join("\n") || " "}
          </pre>
        ))}
      </div>
    </div>
  );
}
