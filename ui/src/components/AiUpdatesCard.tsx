import { useCallback, useEffect, useRef, useState } from "react";
import { api, type AiCliStatus, type ClusterAiUpdateStatus, type NodeAiUpdateStatus } from "../api";
import { RefreshIcon } from "./Icons";
import { BUTTON, Block, Card, Empty, LoadError, formatTime } from "./SettingsParts";

const POLL_MS = 3_000;
const PILL = "shrink-0 rounded-full border px-2 text-[11px] leading-4.5 whitespace-nowrap";
const GREEN = "border-emerald-400/30 bg-emerald-400/10 text-emerald-300";
const AMBER = "border-amber-400/30 bg-amber-400/10 text-amber-300";

interface Props {
  online: boolean;
  active: boolean;
}

export function AiUpdatesCard({ online, active }: Props) {
  const [status, setStatus] = useState<ClusterAiUpdateStatus>();
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [pending, setPending] = useState<ReadonlySet<string>>(new Set());
  const [messages, setMessages] = useState<Readonly<Record<string, { ok: boolean; text: string }>>>({});
  const turn = useRef(0);

  const load = useCallback(async (refresh = false) => {
    const own = ++turn.current;
    setLoading(true);
    try {
      const next = await api.clusterAiUpdateStatus(refresh);
      if (turn.current === own) {
        setStatus(next);
        setError("");
      }
    } catch (e) {
      if (turn.current === own) {
        setError(e instanceof Error ? e.message : String(e));
      }
    } finally {
      if (turn.current === own) setLoading(false);
    }
  }, []);

  useEffect(() => {
    if (active && online) void load(false);
  }, [active, online, load]);

  const anyUpdating = status?.nodes.some((n) => n.clis.some((c) => c.updating)) ?? false;
  useEffect(() => {
    if (!active || !online || !anyUpdating) return;
    const id = window.setInterval(() => void load(false), POLL_MS);
    return () => window.clearInterval(id);
  }, [active, online, anyUpdating, load]);

  const runUpdate = async (nodeId: string, cli: AiCliStatus) => {
    const key = `${nodeId}:${cli.provider}`;
    setPending((prev) => new Set(prev).add(key));
    try {
      const res = await api.triggerAiUpdate(nodeId, cli.provider);
      setMessages((prev) => ({ ...prev, [key]: { ok: res.accepted, text: res.message } }));
      void load(false);
    } catch (e) {
      setMessages((prev) => ({
        ...prev,
        [key]: { ok: false, text: e instanceof Error ? e.message : String(e) },
      }));
    } finally {
      setPending((prev) => {
        const next = new Set(prev);
        next.delete(key);
        return next;
      });
    }
  };

  return (
    <Card
      title="서버별 AI CLI 버전 & 업데이트"
      hint="매일 자동으로 설치된 AI CLI의 새 버전을 확인합니다."
      keywords="ai cli 업데이트 claude agy codex gemini opencode"
      action={
        <button
          type="button"
          disabled={!online || loading}
          onClick={() => void load(true)}
          className={`${BUTTON} flex items-center gap-1.5`}
        >
          <RefreshIcon size={13} className={loading ? "animate-spin" : ""} />
          AI 버전 확인
        </button>
      }
    >
      {error && <LoadError what="AI CLI 업데이트 상태를" error={error} onRetry={() => void load(true)} />}
      {status?.nodes.map((node) => (
        <AiNodeRow
          key={node.node_id}
          node={node}
          online={online}
          pending={pending}
          messages={messages}
          onUpdate={runUpdate}
        />
      ))}
      {status?.nodes.length === 0 && <Empty>등록된 서버가 없습니다.</Empty>}
      {!status && !error && <Empty>{online ? "불러오는 중…" : "서버에 연결되어 있지 않습니다."}</Empty>}
    </Card>
  );
}

function AiNodeRow({
  node,
  online,
  pending,
  messages,
  onUpdate,
}: {
  node: NodeAiUpdateStatus;
  online: boolean;
  pending: ReadonlySet<string>;
  messages: Readonly<Record<string, { ok: boolean; text: string }>>;
  onUpdate: (nodeId: string, cli: AiCliStatus) => void;
}) {
  return (
    <Block>
      <div className="flex items-center gap-2">
        <span
          role="img"
          aria-label={node.online ? "온라인" : "오프라인"}
          className={`size-2 shrink-0 rounded-full ${node.online ? "bg-emerald-400" : "border border-muted"}`}
        />
        <span className="truncate font-medium">{node.node_name}</span>
        {node.checked_at && (
          <span className="ml-auto shrink-0 text-[11px] text-muted">확인 {formatTime(node.checked_at)}</span>
        )}
      </div>

      {node.error && (
        <p className="mt-1.5 text-xs text-muted">{node.error}</p>
      )}

      {!node.error && node.clis.length === 0 && (
        <p className="mt-1.5 text-xs text-muted">설치된 AI CLI가 없습니다.</p>
      )}

      {node.clis.length > 0 && (
        <div className="mt-2 flex flex-col gap-1.5">
          {node.clis.map((cli) => {
            const key = `${node.node_id}:${cli.provider}`;
            const working = cli.updating || pending.has(key);
            const msg = messages[key];
            const info = cli.last_message || msg?.text || "";
            const isError = msg && !msg.ok && !cli.updating;
            const [badge, badgeColor] = cli.update_available
              ? ["업데이트 있음", AMBER]
              : cli.latest_version
                ? ["최신", GREEN]
                : ["직접 업데이트", "border-line text-muted"];

            return (
              <div
                key={cli.provider}
                className="rounded-lg border border-line/60 bg-ink/40 px-3 py-2"
              >
                <div className="flex items-center gap-3">
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="font-medium text-xs">{cli.name}</span>
                      <code className="selectable font-mono text-[11px] text-muted">
                        {cli.installed_version ? `v${cli.installed_version}` : "버전 미상"}
                        {cli.update_available && cli.latest_version && ` → v${cli.latest_version}`}
                      </code>
                      <span className={`${PILL} ${badgeColor}`}>{badge}</span>
                    </div>
                    {cli.update_command && (
                      <p className="mt-0.5 font-mono text-[10px] text-muted/80">{cli.update_command}</p>
                    )}
                  </div>
                  <button
                    type="button"
                    disabled={!online || !node.online || working}
                    onClick={() => onUpdate(node.node_id, cli)}
                    className={`${BUTTON} flex shrink-0 items-center gap-1.5`}
                  >
                    {working && (
                      <span
                        aria-hidden
                        className="size-3 animate-spin rounded-full border-2 border-line border-t-shell"
                      />
                    )}
                    {working ? "업데이트 중..." : "업데이트"}
                  </button>
                </div>
                {info && (
                  <p
                    role={isError ? "alert" : "status"}
                    className={`selectable mt-1.5 text-[11px] break-words whitespace-pre-wrap ${
                      isError ? "text-danger" : "text-muted"
                    }`}
                  >
                    {info}
                  </p>
                )}
              </div>
            );
          })}
        </div>
      )}
    </Block>
  );
}
