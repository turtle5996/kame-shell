import { useId, useState, type FormEvent } from "react";
import { api } from "../api";
import type { Node, NodePing, UpdateNodeRequest } from "../types";
import { WolForm } from "./WolForm";

interface Props {
  node: Node;
  /** All servers, any of which can wake this one. */
  nodes: Node[];
  /** The machine running the connected kame-core, which cannot be deleted. */
  isLocal: boolean;
  online: boolean;
  onSetMainHost: (nodeId: string) => Promise<void>;
  onUpdate: (nodeId: string, request: UpdateNodeRequest) => Promise<void>;
  onDelete: (nodeId: string) => Promise<void>;
  /** Reloads servers and AIs. */
  onRefresh: () => Promise<void>;
}

const BUTTON = "shrink-0 rounded-md border border-line px-3 py-1 hover:bg-line disabled:opacity-40";

/** Connection test, API token, Wake-on-LAN, promotion to Main Host and removal of a remote server. */
export function ServerActions({ node, nodes, isLocal, online, onSetMainHost, onUpdate, onDelete, onRefresh }: Props) {
  const [working, setWorking] = useState<"ping" | "token" | "wol" | "main" | "delete">();
  const [confirming, setConfirming] = useState(false);
  const [result, setResult] = useState<NodePing>();
  const [error, setError] = useState("");
  const [editing, setEditing] = useState(false);
  const [token, setToken] = useState("");
  const [saved, setSaved] = useState<"token" | "wol">();
  const [wolOpen, setWolOpen] = useState(false);
  const tokenId = useId();
  const wolId = useId();
  const disabled = !online || working !== undefined;

  const run = async (what: NonNullable<typeof working>, job: () => Promise<void>) => {
    setWorking(what);
    setResult(undefined);
    setSaved(undefined);
    setError("");
    try {
      await job();
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setWorking(undefined);
      setConfirming(false);
    }
  };
  // A successful ping also syncs the AIs of the remote server.
  const ping = () =>
    run("ping", async () => {
      const answer = await api.pingNode(node.id);
      setResult(answer);
      if (answer.ok) await onRefresh();
    });
  const saveToken = () =>
    run("token", async () => {
      await onUpdate(node.id, { api_token: token.trim() });
      setToken("");
      setEditing(false);
      setSaved("token");
    });
  const saveWol = (request: UpdateNodeRequest) =>
    run("wol", async () => {
      await onUpdate(node.id, request);
      setWolOpen(false);
      setSaved("wol");
    });

  return (
    <div className="mb-3 rounded-xl border border-line bg-ink px-3 py-2.5">
      <div className="flex flex-wrap items-center justify-end gap-2">
        <p
          title={node.address ?? undefined}
          className="selectable min-w-32 flex-1 truncate font-mono text-xs text-muted"
        >
          {node.address || "주소 없음"}
        </p>
        {confirming ? (
          <>
            <span className="shrink-0 text-xs">이 서버를 삭제할까요?</span>
            <button
              type="button"
              autoFocus
              disabled={working !== undefined}
              onClick={() => setConfirming(false)}
              className={BUTTON}
            >
              취소
            </button>
          </>
        ) : (
          <>
            {!node.is_main_host && (
              <button
                type="button"
                aria-expanded={editing}
                aria-controls={tokenId}
                title={node.has_api_token ? "저장된 토큰이 있습니다" : undefined}
                onClick={() => setEditing(!editing)}
                className={BUTTON}
              >
                토큰 설정
                {node.has_api_token && (
                  <span role="img" aria-label="저장됨" className="ml-1 text-shell">
                    ✓
                  </span>
                )}
              </button>
            )}
            <button
              type="button"
              aria-expanded={wolOpen}
              aria-controls={wolId}
              title="Wake-on-LAN으로 이 서버의 전원을 켭니다"
              onClick={() => setWolOpen(!wolOpen)}
              className={BUTTON}
            >
              WoL
              {node.wol_enabled && (
                <span role="img" aria-label="사용 중" className="ml-1 text-shell">
                  ✓
                </span>
              )}
            </button>
            <button type="button" disabled={disabled} onClick={() => void ping()} className={BUTTON}>
              {working === "ping" ? "테스트 중…" : "연결 테스트"}
            </button>
            {!node.is_main_host && (
              <button
                type="button"
                disabled={disabled || node.mode === "offline"}
                aria-label={`${node.name} 메인 호스트로 지정`}
                title={
                  node.mode === "offline"
                    ? "오프라인 서버는 지정할 수 없습니다 · 연결 테스트를 먼저 실행하세요"
                    : "새 프로젝트와 허브 대화가 이 서버를 사용합니다"
                }
                onClick={() => void run("main", () => onSetMainHost(node.id))}
                className={BUTTON}
              >
                {working === "main" ? "지정 중…" : "메인 호스트로 지정"}
              </button>
            )}
          </>
        )}
        {!node.is_main_host && !isLocal && (
          <button
            type="button"
            disabled={disabled}
            aria-label={`${node.name} 삭제`}
            onClick={() =>
              confirming ? void run("delete", () => onDelete(node.id)) : setConfirming(true)
            }
            className={`${BUTTON} text-danger`}
          >
            {working === "delete" ? "삭제 중…" : "삭제"}
          </button>
        )}
      </div>
      <form
        id={tokenId}
        hidden={!editing}
        className="mt-2"
        onSubmit={(e: FormEvent) => {
          e.preventDefault();
          if (token.trim() && !disabled) void saveToken();
        }}
      >
        <div className="flex items-center gap-2">
          <input
            type="password"
            autoComplete="off"
            aria-label={`${node.name} API 토큰`}
            value={token}
            onChange={(e) => setToken(e.target.value)}
            placeholder={node.has_api_token ? "저장됨 · 새 토큰으로 교체" : "원격 kame-core의 API 토큰"}
            className="min-w-0 flex-1 rounded-lg border border-line bg-raised px-3 py-1 font-mono text-xs leading-5 placeholder:font-sans placeholder:text-muted"
          />
          <button type="submit" disabled={!token.trim() || disabled} className={BUTTON}>
            {working === "token" ? "저장 중…" : "저장"}
          </button>
        </div>
      </form>
      <div id={wolId} hidden={!wolOpen} className="mt-2">
        {/* Mounted anew, so it starts from what is saved. */}
        {wolOpen && (
          <WolForm
            node={node}
            nodes={nodes}
            disabled={disabled}
            saving={working === "wol"}
            onSave={(request) => void saveWol(request)}
          />
        )}
      </div>
      <p
        role="status"
        className="selectable text-xs break-words"
      >
        {result && (
          <span className={`block ${result.ok ? "text-shell" : "text-danger"}`}>
            {result.ok
              ? `✓ 연결됨 · ${result.latency_ms}ms`
              : `✕ 연결 실패 · ${result.message}`}
          </span>
        )}
        {saved === "wol" && <span className="block text-shell">✓ WoL 설정을 저장했습니다</span>}
        {saved === "token" && (
          <span className="block text-shell">✓ 토큰을 저장했습니다 · 연결 테스트를 실행하세요</span>
        )}
        {error && <span className="block text-danger">✕ {error}</span>}
      </p>
    </div>
  );
}
