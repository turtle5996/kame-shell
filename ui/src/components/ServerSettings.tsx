import { useState, type ReactNode } from "react";
import { api } from "../api";
import type { System } from "../systems";
import {
  OS_NAMES,
  hasGui,
  type AiProfile,
  type CreateNodeRequest,
  type Node,
  type UpdateNodeRequest,
} from "../types";
import { AddServer } from "./AddServer";
import { Badge } from "./Badge";
import { FailoverSettings } from "./FailoverSettings";
import { PairCode } from "./PairCode";
import { ServerActions } from "./ServerActions";
import { Highlight } from "./SettingsParts";

export interface ServerSettingsProps {
  /** The Main Host's first. */
  systems: System[];
  /** The machine this window is connected to; unknown on older servers. */
  localNodeId?: string;
  online: boolean;
  /** The section is showing. */
  active: boolean;
  onPrimaryAi: (nodeId: string, profileId: string) => Promise<void>;
  onSetMainHost: (nodeId: string) => Promise<void>;
  onAddNode: (request: CreateNodeRequest) => Promise<void>;
  onPairNode: (code: string) => Promise<Node>;
  onUpdateNode: (nodeId: string, request: UpdateNodeRequest) => Promise<void>;
  onDeleteNode: (nodeId: string) => Promise<void>;
  /** Reloads servers and AIs. */
  onRefresh: () => Promise<void>;
}

/** Servers, their main AIs, and what happens when the Main Host goes away. */
export function ServerSettings(props: ServerSettingsProps) {
  const { systems, online, active, onPairNode, onAddNode } = props;
  return (
    <>
      <AddServer online={online} onPair={onPairNode} onAdd={onAddNode} />
      <MeshSync systems={systems} online={online} onRefresh={props.onRefresh} />
      {systems.length === 0 && (
        <p className="text-muted">
          {online ? "등록된 서버가 없습니다." : "Main Host에 연결되면 서버가 여기에 표시됩니다."}
        </p>
      )}
      {systems.map((system) => (
        <SystemSettings key={system.node.id} {...props} system={system} />
      ))}
      <FailoverSettings online={online} active={active} />
    </>
  );
}

/** Pairing does this by itself; the button is for servers that were offline then. */
function MeshSync({
  systems,
  online,
  onRefresh,
}: Pick<ServerSettingsProps, "systems" | "online" | "onRefresh">) {
  const [syncing, setSyncing] = useState(false);
  const [done, setDone] = useState("");
  const [error, setError] = useState("");

  const sync = async () => {
    setSyncing(true);
    setDone("");
    setError("");
    try {
      const { total_peers, synced_nodes, failed_nodes } = await api.meshBroadcast();
      const nameOf = (id: string) => systems.find((s) => s.node.id === id)?.node.name ?? id;
      if (total_peers === 0) setDone("동기화할 다른 서버가 없습니다.");
      else if (synced_nodes.length > 0)
        setDone(`✓ ${synced_nodes.length}개 서버 상호 동기화 완료`);
      setError(failed_nodes.map((f) => `✕ ${nameOf(f.node_id)}: ${f.error}`).join("\n"));
      // Synced by now, so a failed refresh must not look like a failed sync.
      await onRefresh().catch(() => {});
    } catch (e) {
      setError(`✕ ${(e as Error).message}`);
    } finally {
      setSyncing(false);
    }
  };

  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5 px-1">
      <button
        type="button"
        disabled={!online || syncing}
        onClick={() => void sync()}
        title="모든 서버가 서로를 알도록 서버 목록을 공유합니다"
        className="shrink-0 rounded-md border border-line px-3 py-1.5 text-xs hover:bg-raised disabled:opacity-40"
      >
        {syncing ? "동기화 중…" : "전체 서버 상호 동기화"}
      </button>
      <p role="status" className="text-xs break-words text-shell empty:hidden">
        {done}
      </p>
      {error && (
        <p
          role="alert"
          className="selectable w-full text-xs break-words whitespace-pre-line text-danger"
        >
          {error}
        </p>
      )}
    </div>
  );
}

function SystemSettings({
  system,
  systems,
  localNodeId,
  online,
  onPrimaryAi,
  onSetMainHost,
  onUpdateNode,
  onDeleteNode,
  onRefresh,
}: ServerSettingsProps & { system: System }) {
  const { node, sun, planets } = system;
  /** The profile being promoted. */
  const [pending, setPending] = useState("");
  const [error, setError] = useState("");

  const choose = async (profileId: string) => {
    setPending(profileId);
    setError("");
    try {
      await onPrimaryAi(node.id, profileId);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setPending("");
    }
  };

  return (
    <section aria-label={node.name}>
      <header className="mb-2 flex items-center gap-2 px-1">
        <span
          className={`size-2 shrink-0 rounded-full ${node.mode === "offline" || !online ? "bg-muted/50" : "bg-shell"}`}
        />
        <h3 className="truncate font-semibold">
          <Highlight text={node.name} />
        </h3>
        {node.is_main_host && <Chip strong>Main Host</Chip>}
        <Chip>{OS_NAMES[node.os]}</Chip>
        <Chip>{hasGui(node) ? "GUI" : "GUI 없음"}</Chip>
      </header>

      {node.is_main_host && <PairCode online={online} />}
      {(!node.is_main_host || node.address) && (
        <ServerActions
          node={node}
          nodes={systems.map((s) => s.node)}
          isLocal={node.id === localNodeId}
          online={online}
          onSetMainHost={onSetMainHost}
          onUpdate={onUpdateNode}
          onDelete={onDeleteNode}
          onRefresh={onRefresh}
        />
      )}

      <h4 className="mb-1.5 px-1 text-xs text-muted">태양 AI (메인 AI)</h4>
      {sun ? (
        <ul className="grid grid-cols-2 gap-2">
          {/* By name, so a card stays put when it becomes the Sun. */}
          {[sun, ...planets]
            .sort((a, b) => a.name.localeCompare(b.name))
            .map((p) => (
              <AiCard
                key={p.id}
                profile={p}
                isSun={p === sun}
                disabled={!online || pending !== ""}
                pending={pending === p.id}
                onChoose={() => void choose(p.id)}
              />
            ))}
        </ul>
      ) : (
        <p className="rounded-lg border border-dashed border-line px-3 py-3 text-muted">
          이 서버에서 실행하는 AI가 없습니다.
        </p>
      )}
      {error && (
        <p role="alert" className="selectable mt-2 break-words text-danger">
          {error}
        </p>
      )}
    </section>
  );
}

interface CardProps {
  profile: AiProfile;
  isSun: boolean;
  disabled: boolean;
  pending: boolean;
  onChoose: () => void;
}

function AiCard({ profile, isSun, disabled, pending, onChoose }: CardProps) {
  const { color } = profile;
  return (
    <li
      className="flex items-center gap-3 rounded-lg border border-line bg-ink p-3"
      style={isSun ? { borderColor: `color-mix(in srgb, ${color} 65%, transparent)` } : undefined}
    >
      <span className="grid size-10 shrink-0 place-items-center" aria-hidden>
        <span
          className={`rounded-full ${isSun ? "size-7" : "size-5"}`}
          style={{
            background: isSun
              ? `radial-gradient(circle, color-mix(in srgb, ${color} 25%, white), ${color} 75%)`
              : `radial-gradient(circle at 30% 30%, ${color}, color-mix(in srgb, ${color} 25%, black) 85%)`,
            boxShadow: isSun ? `0 0 16px 2px ${color}` : undefined,
          }}
        />
      </span>
      <div className="min-w-0 flex-1">
        <p className="flex items-center gap-1.5">
          <span className="truncate font-semibold">{profile.name}</span>
          <Badge backend={profile.backend_type} color={color} />
        </p>
        {isSun ? (
          <p className="text-xs leading-6" style={{ color }}>
            ☀️ 태양 (메인 AI)
          </p>
        ) : (
          <p className="flex flex-wrap items-center justify-between gap-x-2 text-xs text-muted">
            🪐 행성
            <button
              type="button"
              disabled={disabled}
              onClick={onChoose}
              aria-label={`${profile.name} 태양으로 지정`}
              className="rounded-md border border-line px-2 leading-5.5 text-text hover:bg-raised disabled:opacity-40"
            >
              {pending ? "지정 중…" : "태양으로 지정"}
            </button>
          </p>
        )}
      </div>
    </li>
  );
}

function Chip({ strong, children }: { strong?: boolean; children: ReactNode }) {
  return (
    <span
      className={`shrink-0 rounded-sm px-1.5 text-[10px] leading-4 font-semibold ${strong ? "bg-shell-deep/60" : "border border-line text-muted"}`}
    >
      {children}
    </span>
  );
}
