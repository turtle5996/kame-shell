import { useCallback, useEffect, useRef, useState } from "react";
import {
  api,
  getConnectionGeneration,
  type ClusterUpdateStatus,
  type Link,
  type NodeUpdateStatus,
} from "../api";
import { AiUpdatesCard } from "./AiUpdatesCard";
import { AppUpdate } from "./AppUpdate";
import { RefreshIcon } from "./Icons";
import { BUTTON, Block, Card, Empty, LoadError, PRIMARY, Row, formatTime } from "./SettingsParts";

const CHECK_MS = 60_000;
/** While a server is updating, or has just been told to. */
const UPDATING_CHECK_MS = 3_000;
/** A server takes a moment to say that it is updating, and is away while it restarts. */
const WATCH_MS = 120_000;

export const UNSUPPORTED = "연결된 서버가 아직 원격 업데이트를 지원하지 않습니다.";
const WAIT_HINT = "AI 작업 완료 후 업데이트하세요";

export const outdatedCount = (status?: ClusterUpdateStatus): number =>
  status?.nodes.filter((n) => n.update_available).length ?? 0;

/** Whether an update would interrupt an AI on this server. */
export const isBusy = (node: Pick<NodeUpdateStatus, "busy_turns" | "running_workers">): boolean =>
  node.busy_turns > 0 || node.running_workers > 0;

/** Why a server cannot be updated right now; undefined when it can. */
export function updateBlocker(node: NodeUpdateStatus): string | undefined {
  if (node.updating) return "업데이트 중입니다";
  if (!node.online) return "서버가 오프라인입니다";
  if (!node.update_available) return "최신 버전입니다";
  if (isBusy(node)) return WAIT_HINT;
  return undefined;
}

/** The servers to update together. The one that passes the requests on restarts last. */
export function updatableNodes(nodes: readonly NodeUpdateStatus[], hubId?: string): NodeUpdateStatus[] {
  const ready = nodes.filter((n) => updateBlocker(n) === undefined);
  return [...ready.filter((n) => n.node_id !== hubId), ...ready.filter((n) => n.node_id === hubId)];
}

/** An older server does not know the endpoint: a 404 that comes without an explanation. */
export const isUnsupported = (error: unknown): boolean =>
  error instanceof Error && error.message === "HTTP 404";

export interface UpdateResult {
  ok: boolean;
  message: string;
  /** Refused to protect running AI work, so it can still be forced. */
  busy: boolean;
}

/** Asks for an update and tells what came of it; `reload` gives the state after a refusal. */
export async function requestUpdate(
  nodeId: string,
  force: boolean,
  reload: () => Promise<ClusterUpdateStatus | undefined>,
): Promise<UpdateResult> {
  try {
    const { accepted, message } = await api.triggerNodeUpdate(nodeId, force);
    return { ok: accepted, message: message || (accepted ? "업데이트를 시작했습니다." : "업데이트하지 못했습니다."), busy: false };
  } catch (e) {
    if (isUnsupported(e)) return { ok: false, message: UNSUPPORTED, busy: false };
    const message = e instanceof Error ? e.message : String(e);
    const node = (await reload())?.nodes.find((n) => n.node_id === nodeId);
    // Errors carry no HTTP status. The refusal names the work, which may have ended by now.
    const busy = !force && ((node !== undefined && isBusy(node)) || /AI.*작업|작업.*(중|진행)/.test(message));
    return { ok: false, message, busy };
  }
}

export type ClusterUpdate = ReturnType<typeof useClusterUpdate>;

/** The versions of all servers, kept up to date while connected. */
export function useClusterUpdate(link: Link, generation: number) {
  /** Undefined until the server has answered, and with one that is too old to. */
  const [status, setStatus] = useState<ClusterUpdateStatus>();
  const [error, setError] = useState("");
  const [unsupported, setUnsupported] = useState(false);
  const [loading, setLoading] = useState(false);
  /** What came of the last request for each server. */
  const [results, setResults] = useState<Readonly<Record<string, UpdateResult>>>({});
  /** Servers whose request has not been answered yet. */
  const [pending, setPending] = useState<ReadonlySet<string>>(new Set());
  /** When the last update was accepted; 0 once that is long ago. */
  const [startedAt, setStartedAt] = useState(0);

  /** Counts the reads, so that an answer overtaken by a later one is dropped. */
  const turn = useRef(0);
  const unanswered = useRef(0);
  const reload = useCallback(async (force = false) => {
    const own = ++turn.current;
    unanswered.current++;
    setLoading(true);
    try {
      const next = await api.clusterUpdateStatus(force);
      if (turn.current === own) {
        setStatus(next);
        setError("");
        setUnsupported(false);
      }
      return next;
    } catch (e) {
      if (turn.current === own) {
        const old = isUnsupported(e);
        setUnsupported(old);
        setError(old ? "" : (e as Error).message);
        // Otherwise what is known stays: a server that updates itself is away for a moment.
        if (old) setStatus(undefined);
      }
      return undefined;
    } finally {
      unanswered.current--;
      if (turn.current === own) setLoading(false);
    }
  }, []);

  // What is known about the servers of one hub means nothing to another.
  useEffect(() => {
    turn.current++;
    setStatus(undefined);
    setError("");
    setUnsupported(false);
    setLoading(false);
    setResults({});
    setPending(new Set());
    setStartedAt(0);
  }, [generation]);

  useEffect(() => {
    if (link === "online") void reload();
  }, [link, generation, reload]);

  const fast = startedAt > 0 || (status?.nodes.some((n) => n.updating) ?? false);
  useEffect(() => {
    if (link !== "online" || unsupported) return;
    // A server that is away keeps the hub waiting; asking again would drop that answer.
    const check = () => {
      if (unanswered.current === 0) void reload();
    };
    const timer = setInterval(check, fast ? UPDATING_CHECK_MS : CHECK_MS);
    return () => clearInterval(timer);
  }, [link, unsupported, fast, reload]);
  useEffect(() => {
    if (!startedAt) return;
    const timer = setTimeout(() => setStartedAt(0), WATCH_MS);
    return () => clearTimeout(timer);
  }, [startedAt]);

  const dismiss = useCallback((nodeId: string) => {
    setResults(({ [nodeId]: _, ...others }) => others);
  }, []);
  const trigger = useCallback(
    async (nodeId: string, force = false): Promise<UpdateResult> => {
      const asked = getConnectionGeneration();
      dismiss(nodeId);
      setPending((all) => new Set(all).add(nodeId));
      const result = await requestUpdate(nodeId, force, reload);
      if (asked !== getConnectionGeneration()) return result;
      setPending((all) => new Set([...all].filter((id) => id !== nodeId)));
      setResults((all) => ({ ...all, [nodeId]: result }));
      if (result.ok) {
        setStartedAt(Date.now());
        void reload();
      }
      return result;
    },
    [dismiss, reload],
  );

  return { status, error, unsupported, loading, results, pending, reload, trigger, dismiss };
}

interface Props {
  updates: ClusterUpdate;
  /** The Main Host, until the connected server has told its own id. */
  mainHostId?: string;
  online: boolean;
  active: boolean;
}

export function UpdateSettings({ updates, mainHostId, online, active }: Props) {
  const { status, error, unsupported, loading, pending, reload, trigger } = updates;
  const [hub, setHub] = useState<NodeUpdateStatus>();
  const [updatingAll, setUpdatingAll] = useState(false);
  const hubSha = status?.hub_sha;

  useEffect(() => {
    if (active && online) void reload();
  }, [active, online, reload]);
  // Only the hub itself tells when it was built.
  useEffect(() => {
    if (!active || !online || hubSha === undefined) return;
    let current = true;
    api.updateStatus().then(
      (own) => current && setHub(own),
      () => current && setHub(undefined),
    );
    return () => {
      current = false;
    };
  }, [active, online, hubSha]);

  const ready = updatableNodes(status?.nodes ?? [], hub?.node_id ?? mainHostId).filter(
    (n) => !pending.has(n.node_id),
  );
  const updateAll = async () => {
    setUpdatingAll(true);
    // One after the other; a server that became busy meanwhile refuses by itself.
    for (const node of ready) await trigger(node.node_id);
    setUpdatingAll(false);
  };
  const outdated = outdatedCount(status);

  return (
    <>
      <AppUpdate active={active} />
      <Card title="현재 버전" keywords="업데이트 확인 허브 빌드">
        <Row
          title={
            status ? (
              <span className="selectable">
                v{status.hub_version} · <code className="font-mono text-xs">{shortSha(status.hub_sha)}</code>
              </span>
            ) : unsupported ? (
              "확인할 수 없음"
            ) : (
              "—"
            )
          }
          hint={
            unsupported
              ? `${UNSUPPORTED} 서버를 한 번 직접 업데이트하면 여기에서 관리할 수 있습니다.`
              : status && (
                  <>
                    빌드 {buildTime(hub?.built_at)}
                    {" · "}
                    <span className={outdated > 0 ? "text-amber-300" : "text-emerald-300"}>
                      {outdated > 0 ? `서버 ${outdated}대에 업데이트가 있습니다` : "대기 중인 업데이트가 없습니다"}
                    </span>
                  </>
                )
          }
        >
          <button
            type="button"
            disabled={!online || loading}
            onClick={() => void reload(true)}
            className={`${BUTTON} flex items-center gap-1.5`}
          >
            <RefreshIcon size={13} className={loading ? "animate-spin" : ""} />
            업데이트 확인
          </button>
        </Row>
      </Card>

      {!unsupported && (
        <Card
          title="클러스터 서버별 버전 & 원격 업데이트"
          hint="AI가 작업 중인 서버는 작업이 끝난 뒤에 업데이트합니다."
          keywords="서버 업데이트 강제 업데이트 git sha"
          action={
            <button
              type="button"
              disabled={!online || updatingAll || ready.length === 0}
              title={ready.length === 0 ? "지금 업데이트할 수 있는 서버가 없습니다" : ready.map((n) => n.node_name).join(", ")}
              onClick={() => void updateAll()}
              className={PRIMARY}
            >
              {updatingAll ? "요청 중…" : "대기 중인 서버 전체 업데이트"}
            </button>
          }
        >
          {error && <LoadError what="업데이트 상태를" error={error} onRetry={() => void reload()} />}
          {status?.nodes.map((node) => (
            <NodeRow key={node.node_id} node={node} updates={updates} online={online} />
          ))}
          {status?.nodes.length === 0 && <Empty>등록된 서버가 없습니다.</Empty>}
          {!status && !error && <Empty>{online ? "불러오는 중…" : "서버에 연결되어 있지 않습니다."}</Empty>}
        </Card>
      )}

      <AiUpdatesCard online={online} active={active} />
    </>
  );
}

const shortSha = (sha: string) => sha.slice(0, 8) || "알 수 없음";
/** Shows what it cannot read as it is. */
const buildTime = (at?: string) => (at && Number.isNaN(Date.parse(at)) ? at : formatTime(at));

const PILL = "shrink-0 rounded-full border px-2 text-[11px] leading-4.5 whitespace-nowrap";
const GREEN = "border-emerald-400/30 bg-emerald-400/10 text-emerald-300";
const AMBER = "border-amber-400/30 bg-amber-400/10 text-amber-300";

interface NodeRowProps {
  node: NodeUpdateStatus;
  updates: Pick<ClusterUpdate, "results" | "pending" | "trigger" | "dismiss">;
  online: boolean;
}

export function NodeRow({ node, updates, online }: NodeRowProps) {
  const { trigger, dismiss } = updates;
  const [confirming, setConfirming] = useState(false);
  const id = node.node_id;
  const result = updates.results[id];
  const asking = updates.pending.has(id);
  const working = asking || node.updating;
  const refused = result && !result.ok && !node.updating ? result : undefined;
  const news = node.last_message || (result?.ok ? result.message : "");
  const blocker = online ? updateBlocker(node) : "서버에 연결되어 있지 않습니다";
  const [version, color] = node.update_available
    ? ["업데이트 있음", AMBER]
    : node.online && node.git_sha
      ? ["최신", GREEN]
      : ["확인 불가", "border-line text-muted"];
  const close = () => {
    setConfirming(false);
    dismiss(id);
  };
  const start = (force: boolean) => {
    setConfirming(false);
    void trigger(id, force);
  };

  return (
    <Block>
      <div className="flex items-center gap-4">
        <div className="min-w-0 flex-1">
          <div className="flex min-w-0 items-center gap-2">
            <span
              role="img"
              aria-label={node.online ? "온라인" : "오프라인"}
              title={node.online ? "온라인" : "오프라인"}
              className={`size-2 shrink-0 rounded-full ${node.online ? "bg-emerald-400" : "border border-muted"}`}
            />
            <span className="truncate font-medium">{node.node_name}</span>
            <span className={`${PILL} border-line text-muted`}>
              {node.os}/{node.arch}
            </span>
          </div>
          <div className="mt-1.5 flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-muted">
            <code title={`v${node.version} · 빌드 ${buildTime(node.built_at)}`} className="selectable font-mono">
              {shortSha(node.git_sha)}
              {node.update_available && node.latest_sha && ` → ${shortSha(node.latest_sha)}`}
            </code>
            <span className={`${PILL} ${color}`}>{version}</span>
            {node.online && !node.updating && (
              <span className={isBusy(node) ? "text-amber-300" : undefined}>
                {isBusy(node) ? "AI 작업 중 — 안전 대기" : "대기 중"}
              </span>
            )}
          </div>
        </div>
        {/* A disabled button shows no tooltip in some webviews, so what is around it does. */}
        <span title={blocker} className="shrink-0">
          <button
            type="button"
            aria-label={`${node.node_name} 업데이트`}
            disabled={working || blocker !== undefined}
            onClick={() => start(false)}
            className={`${BUTTON} flex items-center gap-1.5`}
          >
            {working && <span aria-hidden className="size-3 animate-spin rounded-full border-2 border-line border-t-shell" />}
            {working ? "업데이트 중..." : "업데이트"}
          </button>
        </span>
      </div>
      {refused ? (
        <div className="mt-2 flex flex-wrap items-center gap-2 text-xs">
          <p role="alert" className="selectable min-w-0 flex-1 break-words whitespace-pre-wrap text-danger">
            {confirming ? "진행 중인 AI 작업이 중단될 수 있습니다. 그래도 업데이트할까요?" : refused.message}
          </p>
          {refused.busy && (
            <button
              type="button"
              disabled={!online || !node.online}
              onClick={() => (confirming ? start(true) : setConfirming(true))}
              className={`${BUTTON} text-danger`}
            >
              {confirming ? "중단하고 업데이트" : "강제 업데이트"}
            </button>
          )}
          <button type="button" onClick={close} className={BUTTON}>
            {confirming ? "취소" : "닫기"}
          </button>
        </div>
      ) : (
        news && (
          <p role="status" className="selectable mt-2 text-xs break-words whitespace-pre-wrap text-muted">
            {news}
          </p>
        )
      )}
    </Block>
  );
}
