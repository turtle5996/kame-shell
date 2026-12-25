import { useState, type FormEvent } from "react";
import type { Node, UpdateNodeRequest } from "../types";
import { Switch } from "./SettingsParts";

interface Props {
  node: Node;
  nodes: Node[];
  disabled: boolean;
  saving: boolean;
  onSave: (request: UpdateNodeRequest) => void;
}

const FIELD =
  "min-w-0 rounded-lg border border-line bg-raised px-3 py-1 text-xs leading-5 placeholder:text-muted";

/** Wake-on-LAN settings of a server. */
export function WolForm({ node, nodes, disabled, saving, onSave }: Props) {
  const [enabled, setEnabled] = useState(node.wol_enabled ?? false);
  const [mac, setMac] = useState(node.wol_mac ?? "");
  const [relay, setRelay] = useState(node.wol_relay_node_id ?? "");
  const [broadcast, setBroadcast] = useState(node.wol_broadcast ?? "");
  const relays = nodes.filter((n) => n.id !== node.id);
  const missingMac = enabled && !mac.trim();

  return (
    <form
      className="flex flex-col gap-2 text-xs"
      onSubmit={(e: FormEvent) => {
        e.preventDefault();
        if (disabled || missingMac) return;
        onSave({
          wol_enabled: enabled,
          wol_mac: mac.trim(),
          wol_relay_node_id: relay,
          wol_broadcast: broadcast.trim(),
        });
      }}
    >
      <div className="flex items-center justify-between gap-2">
        <span>Wake-on-LAN 사용</span>
        <Switch
          label={`${node.name} Wake-on-LAN 사용`}
          checked={enabled}
          disabled={disabled}
          onChange={setEnabled}
        />
      </div>
      <label className="grid grid-cols-[7rem_1fr] items-center gap-2">
        <span className="text-muted">MAC 주소</span>
        <input
          autoComplete="off"
          spellCheck={false}
          value={mac}
          onChange={(e) => setMac(e.target.value)}
          placeholder="AA:BB:CC:DD:EE:FF"
          className={`${FIELD} font-mono`}
        />
      </label>
      <label className="grid grid-cols-[7rem_1fr] items-center gap-2">
        <span className="text-muted">중계 서버</span>
        <select value={relay} onChange={(e) => setRelay(e.target.value)} className={FIELD}>
          <option value="">자동 (온라인 서버 전체)</option>
          {relays.map((n) => (
            <option key={n.id} value={n.id}>
              {n.name}
            </option>
          ))}
          {relay && !relays.some((n) => n.id === relay) && (
            <option value={relay}>{relay} (알 수 없는 서버)</option>
          )}
        </select>
      </label>
      <label className="grid grid-cols-[7rem_1fr] items-center gap-2">
        <span className="text-muted">브로드캐스트 (선택)</span>
        <input
          autoComplete="off"
          spellCheck={false}
          value={broadcast}
          onChange={(e) => setBroadcast(e.target.value)}
          placeholder="255.255.255.255"
          className={`${FIELD} font-mono`}
        />
      </label>
      <button
        type="submit"
        disabled={disabled || missingMac}
        title={missingMac ? "MAC 주소를 입력하세요" : undefined}
        className="self-end rounded-md border border-line px-3 py-1 hover:bg-line disabled:opacity-40"
      >
        {saving ? "저장 중…" : "저장"}
      </button>
    </form>
  );
}
