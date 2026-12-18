import assert from "node:assert/strict";
import { test } from "node:test";
import {
  commonReset,
  estimateLabel,
  quotaColor,
  quotaDisplayText,
  quotaDisplayValue,
  quotaHighlights,
  resetText,
  shownQuotas,
} from "../src/quota.ts";
import type { ProviderQuota, QuotaBucket } from "../src/types.ts";

const NOW = Date.parse("2026-01-01T00:00:00Z");
const MINUTE = 60_000;
const after = (minutes: number) => resetText(new Date(NOW + minutes * MINUTE).toISOString(), NOW);

const bucket = (remaining: number, reset_at?: string): QuotaBucket => ({
  id: `${remaining}`,
  label: "5시간",
  window: "5h",
  used_percent: 100 - remaining,
  remaining_percent: remaining,
  reset_at,
});
const weekly = (remaining: number): QuotaBucket => ({ ...bucket(remaining), label: "주간", window: "weekly" });
const quota = (provider: string, buckets: QuotaBucket[], more: Partial<ProviderQuota> = {}): ProviderQuota => ({
  provider,
  name: provider,
  buckets,
  status: "live",
  ...more,
});

test("resets are told in the two largest units", () => {
  assert.equal(after(4 * 60 + 15), "4시간 15분 후 초기화");
  assert.equal(after((3 * 24 + 22) * 60 + 5), "3일 22시간 후 초기화");
  assert.equal(after(60), "1시간 후 초기화");
  assert.equal(after(1440), "1일 후 초기화");
  assert.equal(after(0.5), "1분 후 초기화");
  assert.equal(after(-5), "곧 초기화");
  assert.equal(resetText(null, NOW), undefined);
  assert.equal(resetText("soon", NOW), undefined);
});

test("a quota is shown as what is left or as what is used", () => {
  assert.equal(quotaDisplayValue(77, "remaining"), 77);
  assert.equal(quotaDisplayValue(77, "used"), 23);
  assert.equal(quotaDisplayText(77, "remaining"), "77% 남음");
  assert.equal(quotaDisplayText(77, "used"), "23% 사용");
  for (const [remaining, left] of [[120, 100], [-3, 0], [84.7, 85], [15.4, 15], [50.5, 51]] as const) {
    assert.equal(quotaDisplayValue(remaining, "remaining"), left);
    assert.equal(quotaDisplayValue(remaining, "used"), 100 - left);
  }
});

test("the color follows what is left", () => {
  const colors = [100, 40, 39, 16, 15, 0].map((remaining) => quotaColor(remaining).text.split("-")[1]);
  assert.deepEqual(colors, ["emerald", "emerald", "amber", "amber", "red", "red"]);
  assert.match(quotaColor(90).bar, /emerald.*cyan/);
  // The color changes with the number that is shown: 85% used is red, 84% is not.
  for (const [remaining, used, color] of [[15.4, 85, "red"], [15.6, 84, "amber"]] as const) {
    assert.equal(quotaDisplayValue(remaining, "used"), used);
    assert.match(quotaColor(remaining).bar, new RegExp(color));
  }
});

test("a provider has one reset time only when its buckets agree", () => {
  assert.equal(commonReset(quota("claude", [bucket(1, "a"), bucket(2, "a")])), "a");
  assert.equal(commonReset(quota("claude", [bucket(1, "a"), bucket(2, "b")])), undefined);
  assert.equal(commonReset(quota("claude", [bucket(1, "a")], { reset_at: "c" })), "c");
  assert.equal(commonReset(quota("claude", [])), undefined);
});

test("the status bar shows the 5h and weekly limits of Antigravity, Claude and Codex", () => {
  const shown = (...providers: ProviderQuota[]) =>
    quotaHighlights(providers).map((h) => [
      h.provider,
      ...h.windows.map((w) => `${w.bucket.remaining_percent} ${w.label}`),
    ]);
  assert.deepEqual(
    shown(
      quota("claude-cli", [weekly(34), bucket(71)]),
      quota("codex-cli", [weekly(60)]),
      quota("opencode-cli", [bucket(1)]),
      quota("agy-cli", [bucket(85)]),
    ),
    [["agy-cli", "85 5h"], ["claude-cli", "71 5h", "34 주간"], ["codex-cli", "60 주간"]],
  );
  assert.deepEqual(shown(quota("claude", [bucket(50)], { status: "estimated" }), quota("agy-cli", [])), []);
});

test("Antigravity shows the scarcest group of every window, Gemini when they are equal", () => {
  const labels = (gemini: [number, number], other: [number, number]) =>
    quotaHighlights([
      quota("agy-cli", [
        { ...bucket(gemini[0]), label: "Gemini 5h" },
        { ...weekly(gemini[1]), label: "Gemini 주간" },
        { ...bucket(other[0]), label: "Claude/GPT 5h" },
        { ...weekly(other[1]), label: "Claude/GPT 주간" },
      ]),
    ])[0].windows.map((w) => w.bucket.label);
  assert.deepEqual(labels([85, 54], [100, 100]), ["Gemini 5h", "Gemini 주간"]);
  assert.deepEqual(labels([100, 100], [100, 100]), ["Gemini 5h", "Gemini 주간"]);
  assert.deepEqual(labels([85, 54], [100, 10]), ["Gemini 5h", "Claude/GPT 주간"]);
});

test("standalone Gemini is left out of the quotas, Antigravity is not", () => {
  const all = ["gemini-cli", "google", "Gemini-CLI", "antigravity", "agy-cli", "claude"].map((p) => quota(p, [bucket(50)]));
  assert.deepEqual(shownQuotas(all).map((p) => p.provider), ["antigravity", "agy-cli", "claude"]);
  assert.deepEqual(quotaHighlights(all).map((h) => h.provider), ["antigravity", "claude"]);
  assert.deepEqual(quotaHighlights([quota("gemini-cli", [bucket(50)]), quota("google", [bucket(50)])]), []);
});

test("only API providers are said to use a key", () => {
  for (const cli of ["claude-cli", "agy-cli", "codex-cli", "opencode-cli"]) {
    assert.equal(estimateLabel(cli), "CLI · 사용 기록 없음");
  }
  for (const api of ["anthropic", "openai"]) assert.equal(estimateLabel(api), "API 키 · 추정치");
});
