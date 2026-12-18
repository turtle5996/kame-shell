import { useEffect, useState } from "react";
import { api } from "../api";
import type { AiProfile, Node, UsageSummary, UsageTotals } from "../types";
import { loadQuotas, useQuotas } from "../useQuotas";
import { QuotaControls, QuotaList, QuotaModeToggle } from "./QuotaList";
import { Card, Empty, LoadError, Segmented } from "./SettingsParts";

type Period = "1" | "7" | "30";
type Grouping = "model" | "profile" | "day";

/** Name of the time zone this many minutes east of UTC: `KST`, `UTC`, `UTC-5`, `UTC+5:30`. */
export function timezoneLabel(offsetMinutes: number): string {
  if (offsetMinutes === 540) return "KST";
  if (offsetMinutes === 0) return "UTC";
  const size = Math.abs(offsetMinutes);
  const minutes = size % 60;
  return `UTC${offsetMinutes < 0 ? "-" : "+"}${Math.floor(size / 60)}${minutes ? `:${String(minutes).padStart(2, "0")}` : ""}`;
}

const GROUP_TITLES: Record<Grouping, string> = {
  model: "모델",
  profile: "프로필",
  day: "날짜",
};

function groupTitle(grouping: Grouping): string {
  const title = GROUP_TITLES[grouping];
  // The server cuts days at midnight of the time zone that `usageSince` sends.
  return grouping === "day" ? `${title} (${timezoneLabel(-new Date().getTimezoneOffset())})` : title;
}

interface Props {
  nodes: Node[];
  profiles: AiProfile[];
  /** Today's totals. They change with every recorded use, which reloads this view. */
  today?: UsageSummary;
  online: boolean;
  active: boolean;
}

const count = new Intl.NumberFormat("ko", { notation: "compact", maximumFractionDigits: 1 });
const exact = new Intl.NumberFormat("ko");
const total = (t: UsageTotals) =>
  t.input_tokens + t.output_tokens + t.cache_read_tokens + t.cache_write_tokens;
const dollars = (value: number) => `$${value.toFixed(value > 0 && value < 0.1 ? 4 : 2)}`;

function startOf(period: Period): Date {
  const from = new Date();
  from.setHours(0, 0, 0, 0);
  from.setDate(from.getDate() - (Number(period) - 1));
  return from;
}

export function UsageSettings({ nodes, profiles, today, online, active }: Props) {
  const [period, setPeriod] = useState<Period>("1");
  const [grouping, setGrouping] = useState<Grouping>("model");
  const [summary, setSummary] = useState<UsageSummary & { grouping: Grouping }>();
  const [error, setError] = useState("");
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    if (!active || !online) return;
    let stale = false;
    api.usageSince(startOf(period), grouping).then(
      (next) => {
        if (stale) return;
        setSummary({ ...next, grouping });
        setError("");
      },
      (e: Error) => stale || setError(e.message),
    );
    return () => {
      stale = true;
    };
  }, [active, online, period, grouping, today, attempt]);

  const totals = summary?.totals;
  const groups = [...(summary?.groups ?? [])].sort((a, b) =>
    summary?.grouping === "day" ? b.key.localeCompare(a.key) : total(b) - total(a),
  );
  const most = Math.max(1, ...groups.map(total));
  const nameOf = (key: string) =>
    summary?.grouping === "profile"
      ? (profiles.find((p) => p.id === key)?.name ?? key)
      : key || "기본 모델";

  return (
    <>
      <QuotaCard nodes={nodes} today={today} online={online} active={active} />
      <Card
        title="요약"
        keywords="토큰 비용 요청 캐시 적중"
        action={
          <Segmented
            label="기간"
            value={period}
            options={[
              ["1", "오늘"],
              ["7", "최근 7일"],
              ["30", "최근 30일"],
            ]}
            onChange={setPeriod}
          />
        }
      >
        {error && <LoadError what="사용량을" error={error} onRetry={() => setAttempt((n) => n + 1)} />}
        <dl className="grid grid-cols-[1fr_1fr_1.4fr_1fr_0.8fr] divide-x divide-line">
          {[
            ["예상 비용", totals && dollars(totals.estimated_cost_usd)],
            ["전체 토큰", totals && count.format(total(totals))],
            ["입력 / 출력", totals && `${count.format(totals.input_tokens)} / ${count.format(totals.output_tokens)}`],
            ["캐시 적중", totals && count.format(totals.cache_read_tokens)],
            ["요청", totals && exact.format(totals.requests)],
          ].map(([label, value]) => (
            <div key={label} className="px-4 py-3">
              <dt className="text-xs text-muted">{label}</dt>
              <dd className="mt-0.5 truncate text-lg font-semibold tabular-nums">{value ?? "—"}</dd>
            </div>
          ))}
        </dl>
      </Card>
      <Card
        title="사용 내역"
        keywords="모델별 프로필별 일별 캐시 적중"
        hint="AI가 응답할 때마다 갱신됩니다. 비용은 공개 단가로 계산한 추정치입니다."
        action={
          <Segmented
            label="묶는 기준"
            value={grouping}
            options={[
              ["model", "모델별"],
              ["profile", "프로필별"],
              ["day", "일별"],
            ]}
            onChange={setGrouping}
          />
        }
      >
        {groups.length === 0 ? (
          <Empty>{summary ? "이 기간에 사용한 기록이 없습니다." : online ? "불러오는 중…" : "서버에 연결되면 표시됩니다."}</Empty>
        ) : (
          <table className="w-full table-fixed text-left">
            <thead className="text-xs text-muted">
              <tr className="border-b border-line">
                <th className="w-2/5 px-4 py-2 font-normal">{groupTitle(summary?.grouping ?? grouping)}</th>
                <th className="px-2 py-2 text-right font-normal">입력</th>
                <th className="px-2 py-2 text-right font-normal">출력</th>
                <th className="px-2 py-2 text-right font-normal">캐시 적중</th>
                <th className="px-2 py-2 text-right font-normal">요청</th>
                <th className="px-4 py-2 text-right font-normal">비용</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-line tabular-nums">
              {groups.map((g) => (
                <tr key={g.key}>
                  <td className="px-4 py-2.5">
                    <span className="block truncate font-medium" title={nameOf(g.key)}>
                      {nameOf(g.key)}
                    </span>
                    <span className="mt-1 block h-1 rounded-full bg-line" title={`${exact.format(total(g))} 토큰`}>
                      <span
                        className="block h-full rounded-full bg-shell"
                        style={{ width: `${Math.max(1, (total(g) / most) * 100)}%` }}
                      />
                    </span>
                  </td>
                  <td className="px-2 text-right">{count.format(g.input_tokens)}</td>
                  <td className="px-2 text-right">{count.format(g.output_tokens)}</td>
                  <td
                    className="px-2 text-right"
                    title={`캐시 적중 ${exact.format(g.cache_read_tokens)} · 캐시 저장 ${exact.format(g.cache_write_tokens)}`}
                  >
                    {count.format(g.cache_read_tokens)}
                  </td>
                  <td className="px-2 text-right">{exact.format(g.requests)}</td>
                  <td className="px-4 text-right">{dollars(g.estimated_cost_usd)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </Card>
    </>
  );
}

/** The limits of the plans behind the CLIs of one server. */
function QuotaCard({ nodes, today, online, active }: Omit<Props, "profiles">) {
  const [chosen, setChosen] = useState<string>();
  const nodeId = (nodes.find((n) => n.id === chosen) ?? nodes.find((n) => n.is_main_host) ?? nodes[0])?.id;
  const quotas = useQuotas(nodeId);

  useEffect(() => {
    if (nodeId && active && online) loadQuotas(nodeId, 15_000);
  }, [nodeId, active, online, today]);

  return (
    <Card
      title="실시간 CLI 할당량"
      keywords="Antigravity Claude Codex OpenCode 초기화 남은량 사용량 quota"
      hint="각 AI 요금제의 5시간 및 주간 한도입니다."
      action={
        <div className="flex shrink-0 items-center gap-1.5">
          <QuotaModeToggle />
          <QuotaControls nodes={nodes} nodeId={nodeId} quotas={quotas} online={online} onSelect={setChosen} />
        </div>
      }
    >
      <QuotaList nodeId={nodeId} quotas={quotas} online={online} />
    </Card>
  );
}
