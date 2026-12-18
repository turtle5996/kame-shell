import { useState, type FormEvent } from "react";
import { usePreferences } from "../preferences";
import type { FileTransfer, Node, Project, TransferProgress } from "../types";
import type { Transfers } from "../useTransfers";
import {
  BUTTON,
  Card,
  Empty,
  FIELD,
  Guide,
  Labeled,
  LoadError,
  MONO_FIELD,
  OutcomeText,
  PRIMARY,
  formatSize,
  formatTime,
  useJob,
} from "./SettingsParts";

const STATUS: Record<FileTransfer["status"], [label: string, color: string]> = {
  queued: ["대기 중", "text-muted"],
  transferring: ["전송 중", "text-text"],
  completed: ["완료", "text-shell"],
  failed: ["실패", "text-danger"],
};

interface Props {
  nodes: Node[];
  projects: Project[];
  transfers: Transfers;
  online: boolean;
}

export function TransferSettings({ nodes, projects, transfers, online }: Props) {
  const { list, progress, errors, error, reload } = transfers;
  return (
    <>
      <Card title="채팅에서 보내기" keywords="/send 슬래시 커맨드 가이드" hint="대화창에 입력하면 파일이 바로 전송됩니다.">
        <Guide
          commands={[
            ["/send @노드 ./파일", "기본 위치로 전송"],
            ["/send @노드 ./파일 /to 경로", "받을 경로 지정"],
          ]}
        />
      </Card>
      <SendForm nodes={nodes} projects={projects} transfers={transfers} online={online} />
      <Card
        title="전송 이력"
        keywords="기록 history"
        action={
          <button type="button" disabled={!online} onClick={() => void reload()} className={BUTTON}>
            새로고침
          </button>
        }
      >
        {error && <LoadError what="전송 이력을" error={error} onRetry={() => void reload()} />}
        {list?.length ? (
          <ul className="max-h-120 divide-y divide-line overflow-y-auto">
            {list.map((t) => (
              <TransferRow key={t.id} transfer={t} nodes={nodes} progress={progress[t.id]} error={errors[t.id]} />
            ))}
          </ul>
        ) : (
          !error && (
            <Empty>{list ? "아직 전송한 파일이 없습니다." : online ? "불러오는 중…" : "서버에 연결되면 표시됩니다."}</Empty>
          )
        )}
      </Card>
    </>
  );
}

interface RowProps {
  transfer: FileTransfer;
  nodes: Node[];
  progress?: TransferProgress;
  error?: string;
}

function TransferRow({ transfer: t, nodes, progress, error }: RowProps) {
  const nameOf = (id: string) => nodes.find((n) => n.id === id)?.name ?? id;
  const running = t.status === "queued" || t.status === "transferring";
  const [label, color] = STATUS[progress && running ? "transferring" : t.status] ?? [t.status, "text-muted"];
  const share = running && progress?.total_bytes ? progress.bytes_sent / progress.total_bytes : undefined;
  return (
    <li className="px-4 py-2.5">
      <div className="flex items-baseline gap-3">
        <span className="selectable min-w-0 flex-1 truncate font-mono text-xs" title={`${t.source_path} → ${t.target_path}`}>
          {t.source_path}
        </span>
        <span className={`shrink-0 text-xs tabular-nums ${color}`}>
          {label}
          {share !== undefined && ` ${Math.floor(share * 100)}%`}
        </span>
      </div>
      <p className="mt-0.5 flex gap-3 text-xs text-muted">
        <span className="min-w-0 flex-1 truncate" title={t.target_path}>
          {nameOf(t.source_node_id)} → {nameOf(t.target_node_id)}
          {t.target_path && ` · ${t.target_path}`}
        </span>
        <span className="shrink-0 tabular-nums">
          {t.size_bytes ? `${formatSize(t.size_bytes)} · ` : ""}
          {formatTime(t.created_at)}
        </span>
      </p>
      {share !== undefined && (
        <div className="mt-1.5 h-1 rounded-full bg-line">
          <div className="h-full rounded-full bg-shell" style={{ width: `${share * 100}%` }} />
        </div>
      )}
      {t.status === "failed" && error && (
        <p className="selectable mt-1 text-xs break-words text-danger">{error}</p>
      )}
    </li>
  );
}

function SendForm({ nodes, projects, transfers, online }: Props) {
  const { defaultHostId } = usePreferences();
  const main = nodes.find((n) => n.is_main_host);
  // Empty until chosen, so the defaults follow the list of servers.
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [projectId, setProjectId] = useState("");
  const [path, setPath] = useState("");
  const [targetPath, setTargetPath] = useState("");
  const { working, outcome, run, clear } = useJob<"send">();

  const source = nodes.find((n) => n.id === from) ?? nodes.find((n) => n.id === defaultHostId) ?? main ?? nodes[0];
  const targets = nodes.filter((n) => n !== source);
  const target =
    targets.find((n) => n.id === to) ?? targets.find((n) => n.mode !== "offline") ?? targets[0];
  const folders = projects.filter((p) => p.node_id === source?.id);
  const project = folders.find((p) => p.id === projectId);
  const ready = Boolean(online && source && target && path.trim()) && !working;

  const send = () =>
    run("send", async () => {
      const name = target!.name;
      const sent = await transfers.send({
        source_node_id: source!.id,
        target_node_id: target!.id,
        source_path: path.trim(),
        ...(targetPath.trim() && { target_path: targetPath.trim() }),
        ...(project && { project_id: project.id }),
      });
      if (sent.status === "failed") return { ok: false, message: `${name}(으)로 보내지 못했습니다.` };
      setPath("");
      setTargetPath("");
      return {
        ok: true,
        message: sent.status === "completed" ? `${name}(으)로 보냈습니다.` : `${name}(으)로 전송을 시작했습니다.`,
      };
    });

  return (
    <Card title="파일 보내기" keywords="전송 노드 경로">
      {nodes.length < 2 ? (
        <Empty>서버가 두 대 이상 있어야 파일을 보낼 수 있습니다.</Empty>
      ) : (
        <form
          className="space-y-3 px-4 py-3"
          onChange={clear}
          onSubmit={(e: FormEvent) => {
            e.preventDefault();
            if (ready) void send();
          }}
        >
          <div className="grid grid-cols-2 gap-3">
            <Labeled label="보내는 서버">
              {(id) => (
                <select id={id} value={source?.id} onChange={(e) => setFrom(e.target.value)} className={FIELD}>
                  <NodeOptions nodes={nodes} />
                </select>
              )}
            </Labeled>
            <Labeled label="받는 서버">
              {(id) => (
                <select id={id} value={target?.id} onChange={(e) => setTo(e.target.value)} className={FIELD}>
                  <NodeOptions nodes={targets} />
                </select>
              )}
            </Labeled>
            <Labeled label="프로젝트">
              {(id) => (
                <select id={id} value={project?.id ?? ""} onChange={(e) => setProjectId(e.target.value)} className={FIELD}>
                  <option value="">지정 안 함</option>
                  {folders.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.name}
                    </option>
                  ))}
                </select>
              )}
            </Labeled>
            <Labeled label="파일">
              {(id) => (
                <input
                  id={id}
                  value={path}
                  onChange={(e) => setPath(e.target.value)}
                  placeholder={project ? "프로젝트 폴더 기준 경로" : "파일의 전체 경로"}
                  spellCheck={false}
                  autoCapitalize="off"
                  autoCorrect="off"
                  className={MONO_FIELD}
                />
              )}
            </Labeled>
          </div>
          <div className="flex items-end gap-3">
            <Labeled label="받을 경로 (선택)" className="min-w-0 flex-1">
              {(id) => (
                <input
                  id={id}
                  value={targetPath}
                  onChange={(e) => setTargetPath(e.target.value)}
                  placeholder="비워 두면 서버가 정합니다"
                  spellCheck={false}
                  autoCapitalize="off"
                  autoCorrect="off"
                  className={MONO_FIELD}
                />
              )}
            </Labeled>
            <button type="submit" disabled={!ready} className={`${PRIMARY} py-1.5`}>
              {working ? "보내는 중…" : "보내기"}
            </button>
          </div>
          <OutcomeText outcome={outcome} className="empty:hidden" />
        </form>
      )}
    </Card>
  );
}

export function NodeOptions({ nodes }: { nodes: Node[] }) {
  return nodes.map((n) => (
    <option key={n.id} value={n.id}>
      {n.name}
      {n.mode === "offline" && " (오프라인)"}
    </option>
  ));
}
