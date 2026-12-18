import { useEffect, useState } from "react";
import { setPreferences, usePreferences, type QuotaDisplayMode } from "../preferences";
import {
  commonReset,
  estimateLabel,
  QUOTA_MODE_NAMES,
  quotaColor,
  quotaDisplayText,
  quotaDisplayValue,
  resetText,
} from "../quota";
import type { Node, ProviderQuota, QuotaBucket } from "../types";
import { refreshQuotas, type QuotaState } from "../useQuotas";
import { RefreshIcon } from "./Icons";
import { ProviderLogo } from "./ProviderLogo";
import { Empty, formatTime, LoadError, Segmented } from "./SettingsParts";

/** Shows every quota as what is left or as what is used, in the whole window. */
export function QuotaModeToggle() {
  const { quotaDisplayMode } = usePreferences();
  return (
    <Segmented
      label="할당량 표시 방식"
      value={quotaDisplayMode}
      options={[
        ["remaining", QUOTA_MODE_NAMES.remaining],
        ["used", QUOTA_MODE_NAMES.used],
      ]}
      onChange={(mode) => setPreferences({ quotaDisplayMode: mode })}
    />
  );
}

interface ControlsProps {
  nodes: Node[];
  nodeId?: string;
  quotas: QuotaState;
  online: boolean;
  onSelect: (nodeId: string) => void;
}

/** Picks the server and asks its providers again. */
export function QuotaControls({ nodes, nodeId, quotas, online, onSelect }: ControlsProps) {
  const updated = quotas.data && ` · ${formatTime(quotas.data.fetched_at)} 기준`;
  return (
    <>
      <select
        aria-label="서버 선택"
        value={nodeId ?? ""}
        disabled={nodes.length === 0}
        onChange={(e) => onSelect(e.target.value)}
        className="max-w-44 min-w-0 truncate rounded-md border border-line bg-raised px-2 py-1 text-xs disabled:opacity-50"
      >
        {nodes.map((n) => (
          <option key={n.id} value={n.id}>
            {n.name}
          </option>
        ))}
      </select>
      <button
        type="button"
        aria-label="할당량 새로고침"
        title={`새로고침${updated ?? ""}`}
        disabled={!nodeId || !online || quotas.loading}
        onClick={() => nodeId && refreshQuotas(nodeId)}
        className="grid size-7 shrink-0 place-items-center rounded-md text-muted hover:bg-line hover:text-text disabled:opacity-50"
      >
        <RefreshIcon size={14} className={quotas.loading ? "animate-spin" : ""} />
      </button>
    </>
  );
}

interface ListProps {
  nodeId?: string;
  quotas: QuotaState;
  online: boolean;
}

/** The quotas of every provider on a server. */
export function QuotaList({ nodeId, quotas, online }: ListProps) {
  const { data, error, loading } = quotas;
  const { quotaDisplayMode } = usePreferences();
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const tick = () => setNow(Date.now());
    tick();
    const timer = setInterval(tick, 30_000);
    return () => clearInterval(timer);
  }, [data]);

  return (
    <div aria-busy={loading} className="divide-y divide-line">
      {error && nodeId && (
        <LoadError what="할당량을" error={error} onRetry={() => refreshQuotas(nodeId)} />
      )}
      {data?.providers.map((p) => (
        <ProviderRow key={p.provider} provider={p} now={now} mode={quotaDisplayMode} />
      ))}
      {data?.providers.length === 0 && <Empty>이 서버에서 사용할 수 있는 AI가 없습니다.</Empty>}
      {!data && !error && (
        <Empty>{online ? "불러오는 중…" : "서버에 연결되면 표시됩니다."}</Empty>
      )}
    </div>
  );
}

interface ProviderRowProps {
  provider: ProviderQuota;
  now: number;
  mode: QuotaDisplayMode;
}

function ProviderRow({ provider, now, mode }: ProviderRowProps) {
  const { name, plan, buckets, status, error, today_cost_usd: cost } = provider;
  const reset = commonReset(provider);
  const estimated = status === "estimated";
  return (
    <section aria-label={name} className="px-4 py-3">
      <div className="flex items-center gap-2">
        <ProviderLogo provider={provider.provider} name={name} size={14} />
        <span className="truncate font-medium">{name}</span>
        {plan && (
          <span className="max-w-28 truncate rounded border border-line px-1.5 text-[11px] leading-4 text-muted">
            {plan}
          </span>
        )}
        <span className="ml-auto shrink-0 text-xs text-muted tabular-nums">
          {estimated && buckets.length === 0 ? estimateLabel(provider.provider) : resetText(reset, now)}
        </span>
      </div>
      {buckets.length > 0 && (
        <ul className="mt-2 space-y-2">
          {buckets.map((b) => (
            <BucketRow
              key={b.id}
              bucket={b}
              mode={mode}
              reset={b.reset_at === reset ? undefined : resetText(b.reset_at, now)}
            />
          ))}
        </ul>
      )}
      {buckets.length === 0 && status === "live" && (
        <p className="mt-1 text-xs text-muted">할당량 정보가 없습니다.</p>
      )}
      {status === "unavailable" && (
        <p className="selectable mt-1 text-xs break-words text-muted">
          {error || "할당량을 확인할 수 없습니다."}
        </p>
      )}
      {status !== "unavailable" && error && (
        <p className="selectable mt-1 text-xs break-words text-danger">{error}</p>
      )}
      {(estimated || cost != null) && (
        <p className="mt-1.5 text-xs text-muted tabular-nums">
          {estimated && buckets.length > 0 && "추정치 · "}오늘 ${(cost ?? 0).toFixed(2)}
        </p>
      )}
    </section>
  );
}

interface BucketRowProps {
  bucket: QuotaBucket;
  mode: QuotaDisplayMode;
  reset?: string;
}

function BucketRow({ bucket, mode, reset }: BucketRowProps) {
  const value = quotaDisplayValue(bucket.remaining_percent, mode);
  const color = quotaColor(bucket.remaining_percent);
  return (
    <li className="text-xs">
      <div className="flex items-baseline gap-2">
        <span className="min-w-0 truncate text-muted">{bucket.label}</span>
        {reset && <span className="shrink-0 text-[11px] text-muted/80 tabular-nums">{reset}</span>}
        <span className={`ml-auto shrink-0 font-medium tabular-nums ${color.text}`}>
          {quotaDisplayText(bucket.remaining_percent, mode)}
        </span>
      </div>
      <div
        role="meter"
        aria-label={`${bucket.label} ${QUOTA_MODE_NAMES[mode]}`}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={value}
        className="mt-1 h-1 overflow-hidden rounded-full bg-line"
      >
        <div className={`h-full rounded-full transition-[width] ${color.bar}`} style={{ width: `${value}%` }} />
      </div>
    </li>
  );
}
