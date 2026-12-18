import type { QuotaDisplayMode } from "./preferences";
import type { ProviderQuota, QuotaBucket } from "./types";

/** Standalone Gemini, which servers may still report although Antigravity covers it. */
const HIDDEN = /^(google|gemini(-cli|-api)?)$/;

export const shownQuotas = (providers: readonly ProviderQuota[]): ProviderQuota[] =>
  providers.filter((p) => !HIDDEN.test(p.provider.toLowerCase()));

/** Why a provider without limits shows none. A CLI uses its own login, never an API key. */
export const estimateLabel = (provider: string) =>
  provider.endsWith("-cli") ? "CLI · 사용 기록 없음" : "API 키 · 추정치";

const clampPercent = (percent: number) => Math.min(100, Math.max(0, percent));

/** The whole percentage to show. Both modes round the same way, so they always add up to 100. */
export function quotaDisplayValue(remainingPercent: number, mode: QuotaDisplayMode): number {
  const remaining = Math.round(clampPercent(remainingPercent));
  return mode === "used" ? 100 - remaining : remaining;
}

/** "77% 남음" or "23% 사용". */
export const quotaDisplayText = (remainingPercent: number, mode: QuotaDisplayMode) =>
  `${quotaDisplayValue(remainingPercent, mode)}% ${mode === "used" ? "사용" : "남음"}`;

export const QUOTA_MODE_NAMES: Record<QuotaDisplayMode, string> = { remaining: "남은량", used: "사용량" };

export interface QuotaColor {
  text: string;
  bar: string;
}

const GOOD: QuotaColor = { text: "text-emerald-300", bar: "bg-linear-to-r from-emerald-400 to-cyan-400" };
const LOW: QuotaColor = { text: "text-amber-300", bar: "bg-amber-400" };
const CRITICAL: QuotaColor = { text: "text-red-300", bar: "bg-red-400" };

/** Follows what is left, whichever way it is shown: 10% left and 90% used are both red. */
export function quotaColor(remainingPercent: number): QuotaColor {
  const remaining = quotaDisplayValue(remainingPercent, "remaining");
  return remaining <= 15 ? CRITICAL : remaining < 40 ? LOW : GOOD;
}

/** "4시간 15분 후 초기화"; undefined without a usable time. */
export function resetText(iso: string | null | undefined, now: number): string | undefined {
  const at = iso ? Date.parse(iso) : NaN;
  if (Number.isNaN(at)) return undefined;
  const minutes = Math.ceil((at - now) / 60_000);
  if (minutes <= 0) return "곧 초기화";
  const days = Math.floor(minutes / 1440);
  const hours = Math.floor((minutes % 1440) / 60);
  const parts =
    days > 0
      ? [`${days}일`, hours > 0 && `${hours}시간`]
      : [hours > 0 && `${hours}시간`, minutes % 60 > 0 && `${minutes % 60}분`];
  return `${parts.filter(Boolean).join(" ")} 후 초기화`;
}

/** When everything of a provider resets; undefined when its buckets differ. */
export function commonReset(provider: ProviderQuota): string | undefined {
  if (provider.reset_at) return provider.reset_at;
  const [first, ...rest] = provider.buckets;
  return first?.reset_at && rest.every((b) => b.reset_at === first.reset_at)
    ? first.reset_at
    : undefined;
}

/** Windows of the status bar, in their order. */
const WINDOWS = [
  ["5h", "5h"],
  ["weekly", "주간"],
] as const;

export interface QuotaHighlight {
  provider: string;
  name: string;
  /** The scarcest bucket of each window; a window without buckets is left out. */
  windows: { window: "5h" | "weekly"; label: string; bucket: QuotaBucket }[];
}

/** Live Antigravity, Claude and Codex for the status bar, each with its 5h and weekly limits. */
export function quotaHighlights(providers: readonly ProviderQuota[]): QuotaHighlight[] {
  const live = shownQuotas(providers).flatMap((p) => {
    if (p.status !== "live") return [];
    const windows = WINDOWS.flatMap(([window, label]) => {
      const buckets = p.buckets.filter((b) => b.window === window);
      if (buckets.length === 0) return [];
      // Antigravity has one per group of models. The first one, Gemini, wins a tie.
      const bucket = buckets.reduce((a, b) => (b.remaining_percent < a.remaining_percent ? b : a));
      return [{ window, label, bucket }];
    });
    return windows.length > 0 ? [{ provider: p.provider, name: p.name, windows }] : [];
  });
  return [/^agy|antigravity/, /claude|anthropic/, /codex/].flatMap(
    (pattern) => live.find((p) => pattern.test(p.provider.toLowerCase())) ?? [],
  );
}
